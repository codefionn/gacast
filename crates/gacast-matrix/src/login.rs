//! Sign-in methods beyond a password: discovery, OAuth with dynamic client
//! registration, SSO and the device authorization grant.
//!
//! Browser flows never open the browser here. They send the URL to core as
//! `LoginBrowserUrl`, and the app opens it through its `Browser`. The adapter
//! listens on a loopback port for the redirect, answers one small page, and
//! gives up after ten minutes or when `CancelLogin` arrives.

use std::{sync::Arc, time::Duration};

use gacast_core::Message;
use gacast_core::{Command, Event, IdentityProvider, LoginMethod, ServerFacts, offered_methods};
use matrix_sdk::{
    Client,
    authentication::oauth::{
        ClientId, ClientRegistrationData, OAuthSession, UserSession,
        registration::{ApplicationType, ClientMetadata, Localized, OAuthGrantType},
    },
    config::RequestConfig,
    ruma::{
        DeviceId,
        api::client::{
            discovery::get_authorization_server_metadata::v1::{
                AuthorizationServerMetadata, GrantType, Prompt,
            },
            session::get_login_types::v3::LoginType,
        },
        serde::Raw,
    },
    store::RoomLoadSettings,
    utils::UrlOrQuery,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    sync::oneshot,
};
use url::Url;

use crate::{
    error::{Error, Result},
    qr,
    service::{AccountSession, Inner, SdkSecrets, build_client, enter, store_name},
};

/// How long a browser or device flow may wait for the user.
pub(crate) const FLOW_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// The path the authorization server and SSO redirect to.
const CALLBACK_PATH: &str = "/callback";
const CLIENT_NAME: &str = "gacast";
const CLIENT_URI: &str = "https://github.com/codefionn/gacast";
const SCOPE_API: &str = "urn:matrix:org.matrix.msc2967.client:api:*";
const SCOPE_DEVICE: &str = "urn:matrix:org.matrix.msc2967.client:device:";

/// Asks `server` how it signs people in.
pub(crate) async fn discover(server: &str) -> Result<Vec<LoginMethod>> {
    // A person waits for this. A server that answers 5xx or not at all gets
    // a few quick tries, not the SDK's long backoff.
    let client = Client::builder()
        .server_name_or_homeserver_url(server.trim())
        .request_config(RequestConfig::short_retry().timeout(Duration::from_secs(15)))
        .build()
        .await?;
    let mut facts = ServerFacts::default();
    match client.oauth().server_metadata().await {
        Ok(meta) => {
            facts.oauth = Some((
                meta.issuer.to_string(),
                can_register(&meta),
                meta.device_authorization_endpoint.is_some()
                    && meta.grant_types_supported.contains(&GrantType::DeviceCode),
            ));
        }
        // The server has no authorization server: use its login types.
        Err(e) if e.is_not_supported() => {}
        // Anything else (a 5xx, a timeout) says nothing about the server's
        // methods, so it is an error with the reason.
        Err(e) => {
            tracing::info!("oauth discovery failed: {e}");
            return Err(Error::other(Message::with_error("err.oauth_service", e)));
        }
    }
    if facts.oauth.is_none() {
        let types = client.matrix_auth().get_login_types().await?;
        for flow in types.flows {
            match flow {
                LoginType::Password(_) => facts.password = true,
                LoginType::Sso(sso) => {
                    facts.sso = sso
                        .identity_providers
                        .into_iter()
                        .map(|p| IdentityProvider {
                            id: p.id,
                            name: p.name,
                        })
                        .collect();
                }
                _ => {}
            }
        }
    }
    if facts.oauth.is_none() {
        facts.signup = crate::signup::probe(&client).await;
    }
    facts.qr = facts.oauth.is_some() && supports_qr(&client).await;
    let methods = offered_methods(facts);
    if methods.is_empty() {
        return Err(Error::other("err.no_login_method"));
    }
    Ok(methods)
}

/// Whether the server takes QR logins (MSC4108): its `/versions` lists
/// `org.matrix.msc4108`, or it serves the MSC4388 rendezvous discovery.
pub(crate) async fn supports_qr(client: &Client) -> bool {
    if let Ok(features) = client.unstable_features().await
        && features.iter().any(|f| f.as_str() == "org.matrix.msc4108")
    {
        return true;
    }
    client
        .oauth()
        .msc_4388_rendezvous_server_supported()
        .await
        .unwrap_or(false)
}

fn can_register(meta: &AuthorizationServerMetadata) -> bool {
    meta.prompt_values_supported.contains(&Prompt::Create)
}

/// Makes the cancel slot of a new flow. Returns the flow's id and the
/// receiver its task waits on.
pub(crate) fn register_cancel(inner: &Inner) -> (u64, oneshot::Receiver<()>) {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let (tx, rx) = oneshot::channel();
    *inner.login_cancel.lock().unwrap_or_else(|p| p.into_inner()) = Some((id, tx));
    (id, rx)
}

/// Frees the cancel slot when flow `id` ends. A newer flow's slot stays.
pub(crate) fn clear_cancel(inner: &Inner, id: u64) {
    let mut slot = inner.login_cancel.lock().unwrap_or_else(|p| p.into_inner());
    if slot.as_ref().is_some_and(|(i, _)| *i == id) {
        *slot = None;
    }
}

/// Stops the flow that is waiting, if there is one.
pub(crate) fn cancel(inner: &Inner) {
    let tx = inner
        .login_cancel
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .take();
    if let Some((_, tx)) = tx {
        let _ = tx.send(());
    }
}

/// Ends an OAuth session by revoking its access token at the authorization
/// server (RFC 7009). The server ends the whole session, refresh token
/// included. The SDK's own `logout` refuses an `http` revocation endpoint, which
/// the local test servers use, so the request is made here.
pub(crate) async fn revoke(client: &Client) -> Result<()> {
    let oauth = client.oauth();
    let session = oauth
        .full_session()
        .ok_or_else(|| Error::other("err.not_oauth"))?;
    let meta = oauth.server_metadata().await?;
    // In production builds, refuse to send the access token to a non-HTTPS non-loopback
    // revocation endpoint.
    let endpoint = &meta.revocation_endpoint;
    let is_loopback = matches!(
        endpoint.host_str(),
        Some("127.0.0.1" | "localhost" | "[::1]" | "::1")
    );
    if endpoint.scheme() != "https" && !(cfg!(any(test, feature = "testing")) || is_loopback) {
        return Err(Error::other(
            Message::new("err.revoke_failed").with("status", "insecure revocation endpoint"),
        ));
    }
    let resp = post_form(
        client.http_client().raw(),
        meta.revocation_endpoint,
        &[
            ("token", session.user.tokens.access_token.as_str()),
            ("token_type_hint", "access_token"),
            ("client_id", session.client_id.as_str()),
        ],
    )
    .await?;
    if !resp.status().is_success() {
        return Err(Error::other(
            Message::new("err.revoke_failed").with("status", resp.status().to_string()),
        ));
    }
    Ok(())
}

/// Runs an OAuth, SSO or device-grant sign-in to the end.
pub(crate) async fn run(
    inner: &Arc<Inner>,
    cmd: Command,
    secrets: SdkSecrets,
    rx: oneshot::Receiver<()>,
) -> Result<()> {
    let (server, id) = match &cmd {
        Command::LoginOAuth { server, flow, .. }
        | Command::LoginSso { server, flow, .. }
        | Command::LoginDeviceGrant { server, flow }
        | Command::LoginQr { server, flow }
        | Command::LoginQrScanned { server, flow, .. } => (server.clone(), *flow),
        _ => return Err(Error::other("err.not_a_login_flow")),
    };
    let store = store_name(&server, "browser");
    let flow = Flow {
        inner,
        id,
        server: &server,
        store: &store,
        secrets,
    };
    let r = match cmd {
        Command::LoginOAuth { register, .. } => flow.oauth(register, rx).await,
        Command::LoginSso { provider, .. } => flow.sso(provider, rx).await,
        Command::LoginDeviceGrant { .. } => flow.device(rx).await,
        Command::LoginQr { .. } => flow.qr(None, rx).await,
        Command::LoginQrScanned { data, .. } => flow.qr(Some(data), rx).await,
        _ => unreachable!("checked above"),
    };
    if r.is_err() {
        // Do not leave an SDK store behind whose passphrase the app may drop. The client may
        // still be closing its files, which Windows will not delete while they are open.
        crate::service::remove_store(&inner.data_dir, &store).await;
    }
    r
}

struct Flow<'a> {
    inner: &'a Arc<Inner>,
    /// The flow id core gave this sign-in. Events carry it.
    id: u64,
    server: &'a str,
    store: &'a str,
    secrets: SdkSecrets,
}

impl Flow<'_> {
    async fn client(&self) -> Result<Client> {
        build_client(
            &self.inner.data_dir,
            self.store,
            self.server,
            &self.secrets.passphrase,
            None,
            self.inner.config.force_v2,
        )
        .await
    }

    /// `issuer` names the authorization server of an OAuth sign-in. Without one the sign-in
    /// went through `m.login.sso`.
    async fn finish(&self, client: Client, issuer: Option<String>) -> Result<()> {
        let sso = issuer.is_none();
        let account = AccountSession::new(
            self.inner,
            client,
            self.secrets.protection.clone(),
            self.store.to_owned(),
            issuer,
            sso,
            0,
        )?;
        let blob = account.blob()?;
        enter(self.inner, account, true, Some(blob)).await
    }

    async fn oauth(&self, register: bool, cancel: oneshot::Receiver<()>) -> Result<()> {
        let client = self.client().await?;
        let oauth = client.oauth();
        let meta = oauth.server_metadata().await?;
        let issuer = meta.issuer.to_string();
        let (client_id, cached) = self.register(&client, &issuer).await?;
        let listener = Loopback::bind().await?;
        let mut builder = oauth.login(listener.redirect_uri(), None, None, None);
        if register {
            builder = builder.prompt(vec![Prompt::Create]);
        }
        let data = builder.build().await?;
        self.inner.sink.send(Event::LoginBrowserUrl {
            flow: self.id,
            server: self.server.to_owned(),
            url: data.url.to_string(),
        });
        let callback = match listener
            .wait(
                cancel,
                &self.secrets.browser_done,
                Some(("state", data.state.secret().as_str())),
            )
            .await
        {
            Ok(url) => url,
            Err(e) => {
                oauth.abort_login(&data.state).await;
                if cached && matches!(e, Error::Cancelled) {
                    // The id was not at fault, so the next attempt reuses it.
                    tracing::info!("sign-in cancelled, keeping the registered client id");
                }
                return Err(e);
            }
        };
        if let Err(e) = oauth.finish_login(UrlOrQuery::Url(callback)).await {
            if cached && rejects_client(&e) {
                // The server forgot the client. Register anew next time.
                tracing::info!("the server rejected the registered client id, dropping it");
                self.inner.sink.oauth_client_forgotten(&issuer).await;
            }
            return Err(e.into());
        }
        tracing::info!("oauth sign-in finished for client {}", client_id.as_str());
        self.finish(client, Some(issuer)).await
    }

    /// Makes `client` use a registered client id for `issuer`: the one the
    /// app kept, or a new dynamic registration. The bool says it was kept.
    async fn register(&self, client: &Client, issuer: &str) -> Result<(ClientId, bool)> {
        let oauth = client.oauth();
        if let Some(id) = self.inner.sink.oauth_client_id(issuer).await {
            let id = ClientId::new(id);
            oauth.restore_registered_client(id.clone());
            return Ok((id, true));
        }
        let id = oauth.register_client(&client_metadata()?).await?.client_id;
        self.inner
            .sink
            .oauth_client_registered(issuer, id.as_str())
            .await;
        Ok((id, false))
    }

    async fn sso(&self, provider: Option<String>, cancel: oneshot::Receiver<()>) -> Result<()> {
        let client = self.client().await?;
        let listener = Loopback::bind().await?;
        // The server keeps this query and adds the login token to it. Seeing
        // our nonce again shows the redirect belongs to this attempt.
        let nonce = random_token()?;
        let mut redirect = listener.redirect_uri();
        redirect.query_pairs_mut().append_pair("n", &nonce);
        let url = client
            .matrix_auth()
            .get_sso_login_url(redirect.as_str(), provider.as_deref())
            .await?;
        self.inner.sink.send(Event::LoginBrowserUrl {
            flow: self.id,
            server: self.server.to_owned(),
            url,
        });
        let callback = listener
            .wait(
                cancel,
                &self.secrets.browser_done,
                Some(("n", nonce.as_str())),
            )
            .await?;
        if !callback.query_pairs().any(|(k, v)| k == "n" && v == nonce) {
            return Err(Error::other("err.redirect_mismatch"));
        }
        client
            .matrix_auth()
            .login_with_sso_callback(UrlOrQuery::Url(callback))
            .map_err(Error::external)?
            .initial_device_display_name("gacast")
            .send()
            .await?;
        self.finish(client, None).await
    }

    /// MSC4108 on the new device. Without `scan` this device shows the QR
    /// code; with it, this device scanned the signed-in device's code.
    async fn qr(&self, scan: Option<Vec<u8>>, mut cancel: oneshot::Receiver<()>) -> Result<()> {
        let data = scan.as_deref().map(qr::decode).transpose()?;
        let client = self.client().await?;
        let oauth = client.oauth();
        let meta = oauth.server_metadata().await?;
        let issuer = meta.issuer.to_string();
        // Registers the client, or restores the id the app kept.
        let (_, cached) = self.register(&client, &issuer).await?;
        let registration = ClientRegistrationData::new(client_metadata()?);
        let rejected = std::sync::atomic::AtomicBool::new(false);
        let fail = |e: matrix_sdk::authentication::oauth::qrcode::QRCodeLoginError| {
            rejected.store(qr_rejects_client(&e), std::sync::atomic::Ordering::Relaxed);
            qr::login_error(e)
        };
        let result = {
            let builder = oauth.login_with_qr_code(Some(&registration));
            let run = async {
                match &data {
                    None => {
                        let login = builder.generate();
                        let _pump = qr::watch_login_generated(
                            self.inner,
                            self.id,
                            Box::pin(login.subscribe_to_progress()),
                        );
                        login.await.map_err(&fail)
                    }
                    Some(data) => {
                        let login = builder.scan(data);
                        let _pump = qr::watch_login_scanned(
                            self.inner,
                            self.id,
                            Box::pin(login.subscribe_to_progress()),
                        );
                        login.await.map_err(&fail)
                    }
                }
            };
            tokio::select! {
                r = run => r,
                _ = &mut cancel => Err(Error::Cancelled),
                () = tokio::time::sleep(FLOW_TIMEOUT) => Err(Error::other("err.sign_in_timeout")),
            }
        };
        qr::drop_check_code(self.inner, self.id);
        if cached && rejected.load(std::sync::atomic::Ordering::Relaxed) {
            // The server forgot the client. Register anew next time.
            tracing::info!("the server rejected the registered client id, dropping it");
            self.inner.sink.oauth_client_forgotten(&issuer).await;
        }
        result?;
        self.finish(client, Some(issuer)).await
    }

    async fn device(&self, mut cancel: oneshot::Receiver<()>) -> Result<()> {
        // Registration needs a client without a session: restoring one later
        // needs an unset authentication state, so use a throwaway client.
        let probe = Client::builder()
            .server_name_or_homeserver_url(self.server.trim())
            .build()
            .await?;
        let meta = probe.oauth().server_metadata().await?;
        let issuer = meta.issuer.to_string();
        let endpoint = meta
            .device_authorization_endpoint
            .clone()
            .ok_or_else(|| Error::other("err.no_code_login"))?;
        let http = probe.http_client().raw().clone();
        let device_id = DeviceId::new();
        let scope = format!("openid {SCOPE_API} {SCOPE_DEVICE}{device_id}");
        // A kept client id the server rejects is dropped and registration
        // runs again, once.
        let mut cached = self.inner.sink.oauth_client_id(&issuer).await;
        let (client_id, code) = loop {
            let (client_id, was_cached) = match cached.take() {
                Some(id) => (ClientId::new(id), true),
                None => {
                    let id = probe
                        .oauth()
                        .register_client(&client_metadata()?)
                        .await?
                        .client_id;
                    self.inner
                        .sink
                        .oauth_client_registered(&issuer, id.as_str())
                        .await;
                    (id, false)
                }
            };
            let started = post_form(
                &http,
                endpoint.clone(),
                &[("client_id", client_id.as_str()), ("scope", scope.as_str())],
            )
            .await?;
            if started.status().is_success() {
                break (client_id, read_json::<DeviceCode>(started).await?);
            }
            let status = started.status();
            let body: OAuthErrorBody = read_json(started).await.unwrap_or_default();
            if was_cached && body.error == "invalid_client" {
                tracing::info!("the server rejected the registered client id, registering again");
                self.inner.sink.oauth_client_forgotten(&issuer).await;
                continue;
            }
            return Err(Error::other(
                Message::new("err.request_refused")
                    .with("status", status.to_string())
                    .with("error", body.error),
            ));
        };
        let expires_in = Duration::from_secs(code.expires_in.min(FLOW_TIMEOUT.as_secs()));
        self.inner.sink.send(Event::LoginDeviceCode {
            flow: self.id,
            server: self.server.to_owned(),
            user_code: code.user_code.clone(),
            verification_uri: code.verification_uri.clone(),
            expires_at: now_ms() + expires_in.as_millis() as u64,
        });

        let deadline = tokio::time::Instant::now() + expires_in;
        let mut interval = Duration::from_secs(code.interval.unwrap_or(5).clamp(1, 30));
        let tokens = loop {
            tokio::select! {
                _ = &mut cancel => return Err(Error::Cancelled),
                () = tokio::time::sleep_until(deadline) => {
                    return Err(Error::other("err.code_expired"));
                }
                () = tokio::time::sleep(interval) => {}
            }
            let resp = post_form(
                &http,
                meta.token_endpoint.clone(),
                &[
                    ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                    ("device_code", code.device_code.as_str()),
                    ("client_id", client_id.as_str()),
                ],
            )
            .await?;
            if resp.status().is_success() {
                break read_json::<TokenResponse>(resp).await?;
            }
            let err: OAuthErrorBody = read_json(resp).await.unwrap_or_default();
            match err.error.as_str() {
                "authorization_pending" => {}
                "slow_down" => interval += Duration::from_secs(5),
                "access_denied" => return Err(Error::other("err.sign_in_denied")),
                "invalid_client" => {
                    self.inner.sink.oauth_client_forgotten(&issuer).await;
                    return Err(Error::other("err.client_unknown"));
                }
                "expired_token" => return Err(Error::other("err.code_expired")),
                other => {
                    return Err(Error::other(Message::with_error("err.code_refused", other)));
                }
            }
        };

        let user_id = whoami(&http, probe.homeserver(), &tokens.access_token).await?;
        let session = OAuthSession {
            client_id,
            user: UserSession {
                meta: matrix_sdk::SessionMeta {
                    user_id,
                    device_id: device_id.clone(),
                },
                tokens: matrix_sdk::authentication::SessionTokens {
                    access_token: tokens.access_token,
                    refresh_token: tokens.refresh_token,
                },
            },
        };
        let client = self.client().await?;
        client
            .oauth()
            .restore_session(session, RoomLoadSettings::default())
            .await?;
        self.finish(client, Some(issuer)).await
    }
}

fn client_metadata() -> Result<Raw<ClientMetadata>> {
    let redirect = Url::parse("http://127.0.0.1/callback").map_err(Error::external)?;
    let uri = Url::parse(CLIENT_URI).map_err(Error::external)?;
    let mut meta = ClientMetadata::new(
        ApplicationType::Native,
        vec![
            OAuthGrantType::AuthorizationCode {
                redirect_uris: vec![redirect],
            },
            OAuthGrantType::DeviceCode,
        ],
        Localized::new(uri, []),
    );
    meta.client_name = Some(Localized::new(CLIENT_NAME.to_owned(), []));
    Raw::new(&meta).map_err(Error::external)
}

#[derive(serde::Deserialize)]
struct DeviceCode {
    device_code: String,
    user_code: String,
    verification_uri: String,
    expires_in: u64,
    interval: Option<u64>,
}

#[derive(serde::Deserialize)]
struct TokenResponse {
    access_token: String,
    refresh_token: Option<String>,
}

#[derive(Default, serde::Deserialize)]
struct OAuthErrorBody {
    #[serde(default)]
    error: String,
}

async fn json_or_error<T: serde::de::DeserializeOwned>(
    resp: matrix_sdk::reqwest::Response,
) -> Result<T> {
    let status = resp.status();
    if !status.is_success() {
        let body: OAuthErrorBody = read_json(resp).await.unwrap_or_default();
        return Err(Error::other(
            Message::new("err.request_refused")
                .with("status", status.to_string())
                .with("error", body.error),
        ));
    }
    read_json(resp).await
}

async fn post_form(
    http: &matrix_sdk::reqwest::Client,
    url: Url,
    fields: &[(&str, &str)],
) -> Result<matrix_sdk::reqwest::Response> {
    let body = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(fields)
        .finish();
    http.post(url)
        .header("content-type", "application/x-www-form-urlencoded")
        .body(body)
        .send()
        .await
        .map_err(Error::external)
}

async fn read_json<T: serde::de::DeserializeOwned>(
    resp: matrix_sdk::reqwest::Response,
) -> Result<T> {
    let bytes = resp.bytes().await.map_err(Error::external)?;
    Ok(serde_json::from_slice(&bytes)?)
}

async fn whoami(
    http: &matrix_sdk::reqwest::Client,
    homeserver: Url,
    token: &str,
) -> Result<matrix_sdk::ruma::OwnedUserId> {
    #[derive(serde::Deserialize)]
    struct Who {
        user_id: matrix_sdk::ruma::OwnedUserId,
    }
    let url = homeserver
        .join("_matrix/client/v3/account/whoami")
        .map_err(Error::external)?;
    let resp = http
        .get(url)
        .bearer_auth(token)
        .send()
        .await
        .map_err(Error::external)?;
    let who: Who = json_or_error(resp).await?;
    Ok(who.user_id)
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

fn random_token() -> Result<String> {
    use std::fmt::Write;
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes)
        .map_err(|e| Error::other(Message::with_error("err.no_randomness", e)))?;
    let mut out = String::with_capacity(32);
    for b in bytes {
        let _ = write!(out, "{b:02x}");
    }
    Ok(out)
}

/// True if the token exchange failed because the server does not know the
/// client (`invalid_client`).
fn rejects_client(e: &matrix_sdk::Error) -> bool {
    use matrix_sdk::authentication::oauth::{
        OAuthError,
        error::{BasicErrorResponseType, OAuthAuthorizationCodeError, RequestTokenError},
    };
    let matrix_sdk::Error::OAuth(inner) = e else {
        return false;
    };
    matches!(
        &**inner,
        OAuthError::AuthorizationCode(OAuthAuthorizationCodeError::RequestToken(
            RequestTokenError::ServerResponse(r)
        )) if *r.error() == BasicErrorResponseType::InvalidClient
    )
}

/// True if the QR sign-in failed because the server does not know the client (`invalid_client`),
/// either when the device authorization was requested or when the token was requested.
fn qr_rejects_client(e: &matrix_sdk::authentication::oauth::qrcode::QRCodeLoginError) -> bool {
    use matrix_sdk::authentication::oauth::{
        error::{BasicErrorResponseType, RequestTokenError},
        qrcode::{DeviceAuthorizationOAuthError, DeviceCodeErrorResponseType, QRCodeLoginError},
    };
    let QRCodeLoginError::OAuth(inner) = e else {
        return false;
    };
    match inner {
        DeviceAuthorizationOAuthError::DeviceAuthorization(RequestTokenError::ServerResponse(
            r,
        )) => *r.error() == BasicErrorResponseType::InvalidClient,
        DeviceAuthorizationOAuthError::RequestToken(RequestTokenError::ServerResponse(r)) => {
            *r.error() == DeviceCodeErrorResponseType::Basic(BasicErrorResponseType::InvalidClient)
        }
        _ => false,
    }
}

/// A listener on 127.0.0.1 that waits for the browser's redirect.
pub(crate) struct Loopback {
    listener: TcpListener,
    port: u16,
}

impl Loopback {
    pub async fn bind() -> Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let port = listener.local_addr()?.port();
        Ok(Self { listener, port })
    }

    pub fn redirect_uri(&self) -> Url {
        Url::parse(&format!("http://127.0.0.1:{}{CALLBACK_PATH}", self.port))
            .expect("a loopback URL parses")
    }

    /// Waits for the request to `/callback` that carries an answer (and matches `expected_param`
    /// when supplied, so a stray or attacker-crafted loopback request cannot abort the flow).
    /// Other requests (a favicon, a probe, a wrong state) get 404/400 and are ignored.
    pub async fn wait(
        self,
        mut cancel: oneshot::Receiver<()>,
        done: &str,
        expected_param: Option<(&str, &str)>,
    ) -> Result<Url> {
        let deadline = tokio::time::Instant::now() + FLOW_TIMEOUT;
        loop {
            let mut stream = tokio::select! {
                _ = &mut cancel => return Err(Error::Cancelled),
                () = tokio::time::sleep_until(deadline) => {
                    return Err(Error::other("err.sign_in_timeout"));
                }
                accepted = self.listener.accept() => accepted?.0,
            };
            let head =
                match tokio::time::timeout(Duration::from_secs(5), read_head(&mut stream)).await {
                    Ok(Some(head)) => head,
                    _ => continue,
                };
            let target = head
                .lines()
                .next()
                .and_then(|l| l.strip_prefix("GET "))
                .and_then(|l| l.split_whitespace().next())
                .unwrap_or("/");
            // Require an origin-form path starting with `/` (rejecting authority confusion like
            // `GET @evil/callback`).
            let url = target
                .starts_with('/')
                .then(|| Url::parse(&format!("http://127.0.0.1:{}{target}", self.port)).ok())
                .flatten();
            let is_callback = url.as_ref().is_some_and(|u| {
                u.path() == CALLBACK_PATH
                    && u.query_pairs()
                        .any(|(k, _)| matches!(k.as_ref(), "code" | "error" | "loginToken"))
            });
            let param_ok = match (&url, expected_param) {
                (Some(u), Some((ek, ev))) => u
                    .query_pairs()
                    .any(|(k, v)| k == ek && ct_eq(v.as_bytes(), ev.as_bytes())),
                (Some(_), None) => true,
                (None, _) => false,
            };
            let answer = if is_callback && param_ok { url } else { None };
            let (status, body) = if answer.is_some() {
                ("200 OK", done_page(done))
            } else if is_callback {
                ("400 Bad Request", String::new())
            } else {
                ("404 Not Found", String::new())
            };
            let reply = format!(
                "HTTP/1.1 {status}\r\n\
                 content-type: text/html; charset=utf-8\r\n\
                 cache-control: no-store\r\n\
                 referrer-policy: no-referrer\r\n\
                 x-content-type-options: nosniff\r\n\
                 content-security-policy: default-src 'none'\r\n\
                 content-length: {}\r\n\
                 connection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(reply.as_bytes()).await;
            let _ = stream.shutdown().await;
            if let Some(url) = answer {
                return Ok(url);
            }
        }
    }
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    std::hint::black_box(diff) == 0
}

/// The page the browser shows once the redirect came back. `text` is the app's sentence.
fn done_page(text: &str) -> String {
    let mut safe = String::new();
    for c in text.chars() {
        match c {
            '&' => safe.push_str("&amp;"),
            '<' => safe.push_str("&lt;"),
            '>' => safe.push_str("&gt;"),
            '"' => safe.push_str("&quot;"),
            c => safe.push(c),
        }
    }
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>gacast</title></head><body><p>{safe}</p></body></html>"
    )
}

async fn read_head(stream: &mut tokio::net::TcpStream) -> Option<String> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    while buf.len() < 16 * 1024 {
        let n = stream.read(&mut chunk).await.ok()?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        if buf.windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
    }
    Some(String::from_utf8_lossy(&buf).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_done_page_says_the_text_it_was_given_and_escapes_it() {
        let page = done_page("Du kannst <b>diesen</b> Tab schließen & fertig");
        assert!(
            page.contains("<p>Du kannst &lt;b&gt;diesen&lt;/b&gt; Tab schließen &amp; fertig</p>")
        );
        assert!(page.contains("charset=\"utf-8\""));
    }
    use matrix_sdk::authentication::oauth::{
        OAuthError,
        error::{
            BasicErrorResponse, BasicErrorResponseType, OAuthAuthorizationCodeError,
            RequestTokenError,
        },
    };

    /// Answers every request on a loopback port: `/versions` with a version
    /// list, the auth metadata with `metadata` and `/login` with a password
    /// flow. Returns the homeserver URL.
    async fn fake_server(metadata: &'static str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    return;
                };
                let Some(head) = read_head(&mut sock).await else {
                    continue;
                };
                let path = head
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/")
                    .to_owned();
                let (status, body) = if path.contains("versions") {
                    ("200 OK", r#"{"versions":["v1.11"]}"#)
                } else if path.contains("auth_metadata") {
                    match metadata {
                        "5xx" => ("500 Internal Server Error", r#"{"error":"boom"}"#),
                        _ => (
                            "404 Not Found",
                            r#"{"errcode":"M_UNRECOGNIZED","error":"Unrecognized request"}"#,
                        ),
                    }
                } else if path.contains("/login") {
                    ("200 OK", r#"{"flows":[{"type":"m.login.password"}]}"#)
                } else {
                    ("404 Not Found", "{}")
                };
                let reply = format!(
                    "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(reply.as_bytes()).await;
                let _ = sock.shutdown().await;
            }
        });
        format!("http://127.0.0.1:{port}")
    }

    #[tokio::test]
    async fn a_server_error_from_the_auth_metadata_is_a_discovery_error() {
        let server = fake_server("5xx").await;
        let err = discover(&server).await.expect_err("a 5xx is an error");
        assert!(
            matches!(&err, Error::Other(m) if m.is("err.oauth_service")),
            "the reason is named: {err}"
        );
    }

    #[tokio::test]
    async fn a_server_without_oauth_falls_back_to_the_login_types() {
        let server = fake_server("404").await;
        let methods = discover(&server).await.expect("password server");
        assert_eq!(methods, vec![LoginMethod::Password]);
    }

    fn token_error(kind: BasicErrorResponseType) -> matrix_sdk::Error {
        matrix_sdk::Error::OAuth(Box::new(OAuthError::AuthorizationCode(
            OAuthAuthorizationCodeError::RequestToken(RequestTokenError::ServerResponse(
                BasicErrorResponse::new(kind, None, None),
            )),
        )))
    }

    fn device_error(
        kind: BasicErrorResponseType,
    ) -> matrix_sdk::authentication::oauth::qrcode::QRCodeLoginError {
        use matrix_sdk::authentication::oauth::qrcode::{
            DeviceAuthorizationOAuthError, QRCodeLoginError,
        };
        QRCodeLoginError::OAuth(DeviceAuthorizationOAuthError::DeviceAuthorization(
            RequestTokenError::ServerResponse(BasicErrorResponse::new(kind, None, None)),
        ))
    }

    use matrix_sdk::authentication::oauth::qrcode::DeviceCodeErrorResponseType;

    fn token_request_error(
        kind: DeviceCodeErrorResponseType,
    ) -> matrix_sdk::authentication::oauth::qrcode::QRCodeLoginError {
        use matrix_sdk::authentication::oauth::qrcode::{
            DeviceAuthorizationOAuthError, DeviceCodeErrorResponse, QRCodeLoginError,
        };
        QRCodeLoginError::OAuth(DeviceAuthorizationOAuthError::RequestToken(
            RequestTokenError::ServerResponse(DeviceCodeErrorResponse::new(kind, None, None)),
        ))
    }

    #[test]
    fn a_qr_sign_in_forgets_a_client_rejected_at_the_token_request_too() {
        assert!(qr_rejects_client(&token_request_error(
            DeviceCodeErrorResponseType::Basic(BasicErrorResponseType::InvalidClient)
        )));
        // Waiting, denial and expiry say nothing about the client.
        for kind in [
            DeviceCodeErrorResponseType::AuthorizationPending,
            DeviceCodeErrorResponseType::AccessDenied,
            DeviceCodeErrorResponseType::ExpiredToken,
            DeviceCodeErrorResponseType::Basic(BasicErrorResponseType::InvalidGrant),
        ] {
            assert!(!qr_rejects_client(&token_request_error(kind)));
        }
    }

    #[test]
    fn a_qr_sign_in_forgets_only_a_client_the_server_rejected() {
        assert!(qr_rejects_client(&device_error(
            BasicErrorResponseType::InvalidClient
        )));
        assert!(!qr_rejects_client(&device_error(
            BasicErrorResponseType::InvalidGrant
        )));
        assert!(!qr_rejects_client(
            &matrix_sdk::authentication::oauth::qrcode::QRCodeLoginError::NotFound
        ));
    }

    #[test]
    fn only_invalid_client_means_the_server_forgot_the_client() {
        assert!(rejects_client(&token_error(
            BasicErrorResponseType::InvalidClient
        )));
        assert!(!rejects_client(&token_error(
            BasicErrorResponseType::InvalidGrant
        )));
        assert!(!rejects_client(&matrix_sdk::Error::UnknownError(
            "x".into()
        )));
    }

    #[test]
    fn nonces_are_long_and_do_not_repeat() {
        let (a, b) = (random_token().unwrap(), random_token().unwrap());
        assert_eq!(a.len(), 32);
        assert_ne!(a, b);
    }
}
