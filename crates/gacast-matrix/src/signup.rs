//! Registration through the homeserver's own API (user-interactive auth).
//!
//! Discovery asks the server for its flows with an empty `/register` request, as other
//! clients do. A registration then picks the flow that fits what the user filled in and walks
//! its stages: the dummy stage, an invite code (`m.login.registration_token`), the terms, an
//! email the server confirms, and any other stage on the server's fallback page in the
//! browser. The email and browser stages wait for the user, polling the server, until the
//! user went through them, the flow is cancelled, or ten minutes pass.

use std::{sync::Arc, time::Duration};

use gacast_core::{Command, Event, Message, Policy, Signup, SignupInput, SignupStage, SignupStep};
use matrix_sdk::{
    Client,
    ruma::{
        OwnedClientSecret, UInt,
        api::{
            client::{
                account::{register, request_registration_token_via_email},
                uiaa::{self, AuthType, LoginTermsParams, UiaaInfo},
            },
            error::ErrorKind,
        },
    },
};
use tokio::sync::oneshot;
use zeroize::Zeroizing;

use crate::{
    error::{Error, Result},
    login::FLOW_TIMEOUT,
    service::{Inner, SdkSecrets, build_client, signed_in, store_name},
};

/// How often a waiting stage asks the server whether the user went through it.
const POLL: Duration = Duration::from_secs(3);

/// Asks the server whether and how it lets people register. `None` when it does not, or
/// when its answer says nothing about it.
pub(crate) async fn probe(client: &Client) -> Option<Signup> {
    // No username, no password, no auth: the server answers with its flows and creates
    // nothing.
    let err = match client.send(register::v3::Request::new()).await {
        Ok(_) => {
            tracing::warn!("the server registered an empty request");
            return None;
        }
        Err(e) => e,
    };
    match err.as_uiaa_response() {
        Some(info) => Some(signup_of(info)),
        None => {
            // M_FORBIDDEN is the usual "registration is closed".
            tracing::info!("no registration offered: {err}");
            None
        }
    }
}

/// The flows and policies of a server's answer.
pub(crate) fn signup_of(info: &UiaaInfo) -> Signup {
    let flows = info
        .flows
        .iter()
        .map(|f| {
            f.stages
                .iter()
                .map(|s| SignupStage::from_name(s.as_str()))
                .collect()
        })
        .collect();
    Signup {
        flows,
        policies: policies(info),
    }
}

/// The policies of the terms stage, each in English where the server has it, else in the
/// first language it lists.
fn policies(info: &UiaaInfo) -> Vec<Policy> {
    let Ok(Some(params)) = info.params::<LoginTermsParams>(&AuthType::Terms) else {
        return Vec::new();
    };
    params
        .policies
        .values()
        .filter_map(|def| {
            let t = &def.translations;
            let pick = t
                .get("en")
                .or_else(|| {
                    t.iter()
                        .find(|(lang, _)| lang.starts_with("en"))
                        .map(|(_, v)| v)
                })
                .or_else(|| t.values().next())?;
            let url = url::Url::parse(&pick.url)
                .ok()
                .filter(|u| matches!(u.scheme(), "https" | "http") && u.host_str().is_some())?;
            Some(Policy {
                name: pick.name.clone(),
                url: url.into(),
            })
        })
        .collect()
}

/// What the user filled in on the form.
struct Form {
    homeserver: String,
    username: String,
    password: Zeroizing<String>,
    token: Option<String>,
    email: Option<String>,
    accept_terms: bool,
    flow: u64,
}

impl Form {
    fn from(cmd: Command) -> Option<Self> {
        let Command::Register {
            homeserver,
            username,
            password,
            token,
            email,
            accept_terms,
            flow,
        } = cmd
        else {
            return None;
        };
        let given = |v: Option<String>| v.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty());
        Some(Self {
            homeserver,
            username,
            password: Zeroizing::new(password),
            token: given(token),
            email: given(email),
            accept_terms,
            flow,
        })
    }

    fn input(&self) -> SignupInput {
        SignupInput {
            token: self.token.is_some(),
            email: self.email.is_some(),
            terms: self.accept_terms,
        }
    }

    fn request(&self, auth: Option<uiaa::AuthData>) -> register::v3::Request {
        let mut req = register::v3::Request::new();
        req.username = Some(self.username.clone());
        req.password = Some(self.password.to_string());
        req.initial_device_display_name = Some("gacast".to_owned());
        req.auth = auth;
        req
    }
}

/// Runs a `Register` command to its end. `cancel` resolves when the user cancels.
pub(crate) async fn run(
    inner: &Arc<Inner>,
    cmd: Command,
    secrets: SdkSecrets,
    cancel: oneshot::Receiver<()>,
) -> Result<()> {
    let Some(form) = Form::from(cmd) else {
        unreachable!("the service hands only Register here")
    };
    let store = store_name(&form.homeserver, &form.username);
    let r = register(inner, &form, &store, secrets, cancel).await;
    if r.is_err() {
        // Do not leave an SDK store behind whose passphrase the app may drop. The client may
        // still be closing its files, which Windows will not delete while they are open.
        crate::service::remove_store(&inner.data_dir, &store).await;
    }
    r
}

/// What one request of the flow came back with.
enum Answer {
    Done,
    /// The server wants more: the flows, what is completed, the session.
    More(UiaaInfo),
}

async fn register(
    inner: &Arc<Inner>,
    form: &Form,
    store: &str,
    secrets: SdkSecrets,
    mut cancel: oneshot::Receiver<()>,
) -> Result<()> {
    let client = build_client(
        &inner.data_dir,
        store,
        &form.homeserver,
        &secrets.passphrase,
        None,
        inner.config.force_v2,
    )
    .await?;
    let deadline = tokio::time::Instant::now() + FLOW_TIMEOUT;
    let send = |auth: Option<uiaa::AuthData>| {
        let req = form.request(auth);
        let client = client.clone();
        async move {
            match client.matrix_auth().register(req).await {
                Ok(_) => Ok(Answer::Done),
                Err(e) => match e.as_uiaa_response() {
                    Some(info) => Ok(Answer::More(info.clone())),
                    None => Err(signup_error(Error::from(e))),
                },
            }
        }
    };
    // The first request names the user. The server refuses a name that is taken or not
    // allowed here, before the user does anything else.
    let mut info = match cancellable(&mut cancel, send(None)).await? {
        Answer::Done => return signed_in(inner, client, secrets, store, &form.password).await,
        Answer::More(info) => info,
    };
    #[cfg_attr(not(feature = "testing"), allow(unused_mut))]
    let mut signup = signup_of(&info);
    #[cfg(feature = "testing")]
    for stage in signup.flows.iter_mut().flatten() {
        if inner
            .config
            .browser_stages
            .iter()
            .any(|s| s == stage.name())
        {
            *stage = SignupStage::Browser(stage.name().to_owned());
        }
    }
    let stages = signup
        .pick(form.input())
        .ok_or_else(|| {
            Error::other(
                signup
                    .missing(form.input())
                    .unwrap_or_else(|| Message::new("signup.no_flow")),
            )
        })?
        .to_vec();
    let session = info.session.clone();
    for stage in &stages {
        if completed(&info, stage) {
            continue;
        }
        let mut waiting = Waiting::None;
        loop {
            let auth = match stage {
                SignupStage::Dummy => {
                    let mut d = uiaa::Dummy::new();
                    d.session = session.clone();
                    uiaa::AuthData::Dummy(d)
                }
                SignupStage::Token => {
                    let token = form
                        .token
                        .clone()
                        .ok_or_else(|| Error::other("signup.need_token"))?;
                    let mut t = uiaa::RegistrationToken::new(token);
                    t.session = session.clone();
                    uiaa::AuthData::RegistrationToken(t)
                }
                SignupStage::Terms => {
                    let mut t = uiaa::Terms::new();
                    t.session = session.clone();
                    uiaa::AuthData::Terms(t)
                }
                SignupStage::Email => {
                    let (sid, secret) = match &waiting {
                        Waiting::Email { sid, secret } => (sid.clone(), secret.clone()),
                        _ => {
                            let address = form
                                .email
                                .clone()
                                .ok_or_else(|| Error::other("signup.need_email"))?;
                            let (sid, secret) =
                                cancellable(&mut cancel, mail_link(&client, &address)).await?;
                            inner.sink.send(Event::SignupStep {
                                flow: form.flow,
                                step: SignupStep::CheckEmail { address },
                            });
                            waiting = Waiting::Email {
                                sid: sid.clone(),
                                secret: secret.clone(),
                            };
                            // The user has not opened the link yet.
                            wait(&mut cancel, deadline).await?;
                            (sid, secret)
                        }
                    };
                    email_auth(&sid, &secret, session.clone())?
                }
                SignupStage::Browser(name) => {
                    let session = session
                        .clone()
                        .ok_or_else(|| Error::other("err.no_confirm_session"))?;
                    if !matches!(waiting, Waiting::Browser) {
                        let url = fallback_url(&client, name, &session)?;
                        inner.sink.send(Event::LoginBrowserUrl {
                            flow: form.flow,
                            server: form.homeserver.clone(),
                            url,
                        });
                        waiting = Waiting::Browser;
                        wait(&mut cancel, deadline).await?;
                    }
                    uiaa::AuthData::fallback_acknowledgement(session)
                }
            };
            match cancellable(&mut cancel, send(Some(auth))).await? {
                Answer::Done => {
                    return signed_in(inner, client, secrets, store, &form.password).await;
                }
                Answer::More(next) => {
                    let done = completed(&next, stage);
                    let why = next.auth_error.as_ref().map(|e| e.message.clone());
                    info = next;
                    if done {
                        break;
                    }
                    match stage {
                        // The user has not gone through it yet: ask again in a moment.
                        SignupStage::Email | SignupStage::Browser(_) => {
                            wait(&mut cancel, deadline).await?;
                        }
                        SignupStage::Token => {
                            return Err(Error::other(Message::new("signup.bad_token")));
                        }
                        SignupStage::Dummy | SignupStage::Terms => {
                            return Err(Error::other(
                                Message::new("signup.stage_failed")
                                    .with("stage", stage.name())
                                    .with("error", why.unwrap_or_default()),
                            ));
                        }
                    }
                }
            }
        }
    }
    // Every stage is done, yet the server did not register: it wants a flow this one is
    // not part of.
    Err(Error::other(Message::new("signup.no_flow")))
}

/// A stage that waits for the user, and what it already started.
enum Waiting {
    None,
    Email {
        sid: matrix_sdk::ruma::OwnedSessionId,
        secret: OwnedClientSecret,
    },
    Browser,
}

fn completed(info: &UiaaInfo, stage: &SignupStage) -> bool {
    info.completed.iter().any(|c| {
        let name = c.as_str();
        name == stage.name() || SignupStage::from_name(name) == *stage
    })
}

/// Has the server mail a confirmation link to `address`. Returns the id of the confirmation
/// and the secret that proves it is this client's.
async fn mail_link(
    client: &Client,
    address: &str,
) -> Result<(matrix_sdk::ruma::OwnedSessionId, OwnedClientSecret)> {
    let secret = client_secret()?;
    let req = request_registration_token_via_email::v3::Request::new(
        secret.clone(),
        address.to_owned(),
        UInt::from(1u32),
    );
    let resp = client
        .send(req)
        .await
        .map_err(|e| signup_error(Error::from(e)))?;
    Ok((resp.sid, secret))
}

fn email_auth(
    sid: &matrix_sdk::ruma::OwnedSessionId,
    secret: &OwnedClientSecret,
    session: Option<String>,
) -> Result<uiaa::AuthData> {
    let mut data = serde_json::Map::new();
    data.insert(
        "threepid_creds".to_owned(),
        serde_json::json!({ "sid": sid.as_str(), "client_secret": secret.as_str() }),
    );
    Ok(uiaa::AuthData::new(SignupStage::EMAIL, session, data)?)
}

/// A random client secret: 32 hex digits, which every server accepts.
fn client_secret() -> Result<OwnedClientSecret> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(Error::external)?;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    OwnedClientSecret::try_from(hex).map_err(Error::external)
}

/// The server's page that completes `stage` of `session` in the browser.
pub(crate) fn fallback_url(client: &Client, stage: &str, session: &str) -> Result<String> {
    fallback_url_from_base(client.homeserver(), stage, session)
}

fn fallback_url_from_base(mut url: url::Url, stage: &str, session: &str) -> Result<String> {
    let valid_stage = !stage.is_empty()
        && stage != "."
        && stage != ".."
        && stage
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    if !valid_stage {
        return Err(Error::other("signup.stage_failed"));
    }
    {
        let mut segments = url
            .path_segments_mut()
            .map_err(|()| Error::other("signup.stage_failed"))?;
        segments.pop_if_empty();
        segments.extend(["_matrix", "client", "v3", "auth", stage, "fallback", "web"]);
    }
    url.set_query(None);
    url.set_fragment(None);
    url.query_pairs_mut().append_pair("session", session);
    Ok(url.into())
}

/// Runs `fut` unless the user cancels first.
async fn cancellable<T>(
    cancel: &mut oneshot::Receiver<()>,
    fut: impl std::future::Future<Output = Result<T>>,
) -> Result<T> {
    tokio::select! {
        r = fut => r,
        _ = cancel => Err(Error::Cancelled),
    }
}

/// Waits one poll interval, unless the user cancels or the flow ran out of time.
async fn wait(cancel: &mut oneshot::Receiver<()>, deadline: tokio::time::Instant) -> Result<()> {
    if tokio::time::Instant::now() >= deadline {
        return Err(Error::other("signup.timeout"));
    }
    cancellable(cancel, async {
        tokio::time::sleep(POLL).await;
        Ok(())
    })
    .await
}

/// The message for a refusal of the registration. The server's own words ride along where
/// gacast has no sentence of its own for the reason.
fn signup_error(e: Error) -> Error {
    let kind = match &e {
        Error::Sdk(s) => s.client_api_error_kind(),
        Error::Http(h) => h.client_api_error_kind(),
        _ => None,
    };
    let id = match kind {
        Some(ErrorKind::Forbidden) => "signup.closed",
        Some(ErrorKind::WeakPassword) => "signup.weak_password",
        Some(ErrorKind::Exclusive) => "signup.exclusive",
        Some(ErrorKind::ThreepidInUse) => "signup.email_in_use",
        Some(ErrorKind::ThreepidDenied) => "signup.email_denied",
        Some(ErrorKind::ThreepidMediumNotSupported) => "signup.email_unsupported",
        _ => return e,
    };
    Error::other(Message::with_error(id, server_words(&e)))
}

/// The text of the server's error, without the status and code around it.
fn server_words(e: &Error) -> String {
    let body = match e {
        Error::Sdk(s) => s.as_client_api_error().map(|a| a.body.clone()),
        Error::Http(h) => h.as_client_api_error().map(|a| a.body.clone()),
        _ => None,
    };
    match body {
        Some(matrix_sdk::ruma::api::error::ErrorBody::Standard(b)) => b.message,
        _ => e.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn info(v: serde_json::Value) -> UiaaInfo {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn flows_and_english_policies_are_read_from_the_answer() {
        let i = info(json!({
            "session": "s",
            "flows": [
                {"stages": ["m.login.registration_token", "m.login.terms"]},
                {"stages": ["m.login.recaptcha", "m.login.terms", "m.login.email.identity"]}
            ],
            "params": {
                "m.login.terms": {
                    "policies": {
                        "privacy_policy": {
                            "version": "1.0",
                            "de": {"name": "Datenschutz", "url": "https://h.test/de"},
                            "en": {"name": "Privacy Policy", "url": "https://h.test/en"}
                        },
                        "tos": {
                            "version": "2",
                            "fr": {"name": "Conditions", "url": "https://h.test/fr"}
                        }
                    }
                }
            }
        }));
        let s = signup_of(&i);
        assert_eq!(
            s.flows,
            vec![
                vec![SignupStage::Token, SignupStage::Terms],
                vec![
                    SignupStage::Browser("m.login.recaptcha".into()),
                    SignupStage::Terms,
                    SignupStage::Email
                ],
            ]
        );
        assert_eq!(
            s.policies,
            vec![
                Policy {
                    name: "Privacy Policy".into(),
                    url: "https://h.test/en".into()
                },
                Policy {
                    name: "Conditions".into(),
                    url: "https://h.test/fr".into()
                },
            ]
        );
    }

    #[test]
    fn a_stage_counts_as_completed_by_either_token_name() {
        let i = info(json!({
            "flows": [],
            "completed": ["org.matrix.msc3231.login.registration_token"]
        }));
        assert!(completed(&i, &SignupStage::Token));
        assert!(!completed(&i, &SignupStage::Terms));
    }

    #[test]
    fn the_email_stage_carries_the_confirmation_and_session() {
        let sid: matrix_sdk::ruma::OwnedSessionId = "sid1".try_into().unwrap();
        let secret = client_secret().unwrap();
        assert_eq!(secret.as_str().len(), 32);
        let auth = email_auth(&sid, &secret, Some("sess".into())).unwrap();
        let v = serde_json::to_value(&auth).unwrap();
        assert_eq!(v["type"], "m.login.email.identity");
        assert_eq!(v["session"], "sess");
        assert_eq!(v["threepid_creds"]["sid"], "sid1");
        assert_eq!(v["threepid_creds"]["client_secret"], secret.as_str());
    }

    #[test]
    fn fallback_url_rejects_traversal_and_query_injection() {
        let base = url::Url::parse("https://matrix.example.org/").unwrap();
        let ok = fallback_url_from_base(base.clone(), "m.login.recaptcha", "sess1").unwrap();
        assert!(ok.contains("/_matrix/client/v3/auth/m.login.recaptcha/fallback/web"));
        assert!(fallback_url_from_base(base.clone(), "../evil", "sess1").is_err());
        assert!(fallback_url_from_base(base.clone(), "a/b", "sess1").is_err());
        assert!(fallback_url_from_base(base.clone(), "a?x=1", "sess1").is_err());
        assert!(fallback_url_from_base(base, "a#frag", "sess1").is_err());
    }

    #[test]
    fn policies_drop_non_http_urls() {
        let i = info(json!({
            "session": "s",
            "flows": [],
            "params": {
                "m.login.terms": {
                    "policies": {
                        "evil": {
                            "version": "1",
                            "en": {"name": "Evil", "url": "javascript:alert(1)"}
                        },
                        "good": {
                            "version": "1",
                            "en": {"name": "Good", "url": "https://example.org/terms"}
                        }
                    }
                }
            }
        }));
        let s = signup_of(&i);
        assert_eq!(s.policies.len(), 1);
        assert_eq!(s.policies[0].name, "Good");
    }
}
