//! The SSO and MAS stacks: Dex as an upstream identity provider, Postgres
//! and Matrix Authentication Service, all on the run's private network.
//!
//! Browser-facing URLs (Synapse, Dex, MAS) use host ports that are picked
//! before anything starts and published fixed on 127.0.0.1, so the issuer
//! the services advertise is the URL the host browser opens. Server to
//! server calls use the container names with explicit endpoints, so no
//! container ever needs the host loopback.

use std::collections::HashMap;
use std::time::Duration;

use bollard::Docker;
use url::Url;

use crate::conduit;
use crate::container::{self, Image, Port, Spec};
use crate::pki::Pki;
use crate::synapse::{self, Mode, Options, random_token};
use crate::{Error, Result};

pub const DEX: Image = Image {
    name: "ghcr.io/dexidp/dex",
    tag: "v2.46.0",
};
pub const MAS: Image = Image {
    name: "ghcr.io/element-hq/matrix-authentication-service",
    tag: "1.28.0",
};
/// Exact patch release, so a rebuilt `17` tag cannot change a run.
pub const POSTGRES: Image = Image {
    name: "docker.io/library/postgres",
    tag: "17.11",
};
/// Catches the mail Synapse sends and shows it over an HTTP API.
pub const MAILPIT: Image = Image {
    name: "docker.io/axllent/mailpit",
    tag: "v1.33.1",
};
/// Mailpit's SMTP port on the run network. Plain, no authentication.
pub const MAILPIT_SMTP_PORT: u16 = 1025;
const MAILPIT_HTTP_PORT: &str = "8025/tcp";

/// The static Dex user. Dex's password form logs in by email.
pub const DEX_EMAIL: &str = "dexuser@example.com";
pub const DEX_USERNAME: &str = "dexuser";
pub const DEX_PASSWORD: &str = "dexpass";
/// bcrypt hash (cost 10) of [`DEX_PASSWORD`].
const DEX_PASSWORD_HASH: &str = "$2a$10$UNWpSDSatuyVcuF1Y1w6nOgnxumIGktzuZ7KTfhkxFoNbqsPjrMju";

const DEX_CLIENT_ID: &str = "gacast";
const DEX_PORT: &str = "5556/tcp";
const MAS_PORT: &str = "8080/tcp";
/// MAS id of the Dex upstream provider (a ULID).
pub const MAS_DEX_PROVIDER_ID: &str = "01HFVBY12TMNTYTBV8W921M5FA";
/// Lifetime of MAS access tokens, so that tests exercise refresh.
pub const MAS_ACCESS_TOKEN_TTL_SECS: u32 = 60;
const READY_TIMEOUT: Duration = Duration::from_secs(120);

/// Host-reachable URLs of a started stack.
#[derive(Clone, Debug, Default)]
pub struct Endpoints {
    /// Dex issuer, `http://127.0.0.1:<port>/dex`.
    pub dex: Option<Url>,
    /// MAS public base, `http://127.0.0.1:<port>/`.
    pub mas: Option<Url>,
    /// Conduit client API, `http://127.0.0.1:<port>/`. Set for `Conduit` and
    /// `Federation`.
    pub conduit: Option<Url>,
    /// LiveKit and the jwt service. Set for `SynapseRtc`, `ConduitRtc` and the federation
    /// stacks with calls, where it is Synapse's on `FederationSplitRtc`.
    pub rtc: Option<crate::rtc::Rtc>,
    /// Conduit's own LiveKit and jwt service. Set for `FederationSplitRtc`.
    pub conduit_rtc: Option<crate::rtc::Rtc>,
    /// Mailpit's HTTP API, `http://127.0.0.1:<port>/`. Set for `SynapseEmail`.
    pub mailpit: Option<Url>,
    /// Ports of the services whose pages a browser visits, so the form
    /// browser can tell them from a loopback redirect to the app.
    pub service_ports: Vec<u16>,
}

/// A free port on 127.0.0.1. Another process could grab it before the
/// container does; the window is a few milliseconds. [`crate::Testbed::start`]
/// starts the stack again with new ports when that happens.
pub fn free_port() -> Result<u16> {
    let l = std::net::TcpListener::bind("127.0.0.1:0")
        .map_err(|e| Error::Other(format!("finding a free port: {e}")))?;
    Ok(l.local_addr()
        .map_err(|e| Error::Other(format!("finding a free port: {e}")))?
        .port())
}

/// A free UDP port on 127.0.0.1, for a port published as UDP. A free TCP port is not
/// enough: Windows reserves ranges per protocol (Hyper-V and WSL take UDP ranges of their
/// own), and a UDP bind in one of them is refused. The same race as [`free_port`] applies.
pub fn free_udp_port() -> Result<u16> {
    let s = std::net::UdpSocket::bind("127.0.0.1:0")
        .map_err(|e| Error::Other(format!("finding a free UDP port: {e}")))?;
    Ok(s.local_addr()
        .map_err(|e| Error::Other(format!("finding a free UDP port: {e}")))?
        .port())
}

fn dex_yaml(public: &str, redirect_uri: &str, client_secret: &str) -> String {
    format!(
        r#"issuer: "{public}"
storage:
  type: memory
web:
  http: 0.0.0.0:5556
oauth2:
  skipApprovalScreen: true
enablePasswordDB: true
staticClients:
  - id: {DEX_CLIENT_ID}
    name: gacast
    secret: "{client_secret}"
    redirectURIs:
      - "{redirect_uri}"
staticPasswords:
  - email: "{DEX_EMAIL}"
    hash: "{DEX_PASSWORD_HASH}"
    username: "{DEX_USERNAME}"
    userID: "08a8684b-db88-4b73-90a9-3cd1661f5466"
"#
    )
}

fn dex_name(run_id: &str) -> String {
    format!("{run_id}-dex")
}

fn dex_public(port: u16) -> String {
    format!("http://127.0.0.1:{port}/dex")
}

fn dex_internal(run_id: &str) -> String {
    format!("http://{}:5556/dex", dex_name(run_id))
}

async fn start_dex(
    docker: &Docker,
    run_id: &str,
    labels: &HashMap<String, String>,
    port: u16,
    redirect_uri: &str,
    client_secret: &str,
) -> Result<String> {
    let spec = Spec {
        name: dex_name(run_id),
        image: DEX,
        env: vec![],
        cmd: Some(vec![
            "dex".into(),
            "serve".into(),
            "/etc/dex/gacast.yaml".into(),
        ]),
        labels: labels.clone(),
        network: run_id.to_string(),
        port: Some(Port {
            container: DEX_PORT,
            host: Some(port),
        }),
        files_dir: "/etc/dex".to_string(),
        files: vec![(
            "gacast.yaml".to_string(),
            dex_yaml(&dex_public(port), redirect_uri, client_secret),
        )],
        aliases: Vec::new(),
        extra_ports: Vec::new(),
        join_network_of: None,
    };
    Ok(container::create_and_start(docker, spec).await?.container)
}

/// Synapse `oidc_providers` entry for Dex, with explicit endpoints.
fn synapse_dex_provider(run_id: &str, dex_port: u16, client_secret: &str) -> String {
    let public = dex_public(dex_port);
    let internal = dex_internal(run_id);
    format!(
        r#"sso:
  client_whitelist:
    - "http://127.0.0.1"
    - "http://localhost"
oidc_providers:
  - idp_id: dex
    idp_name: Dex
    discover: false
    # Authlib insists on https endpoints; the testbed is plain http.
    skip_verification: true
    issuer: "{public}"
    client_id: {DEX_CLIENT_ID}
    client_secret: "{client_secret}"
    authorization_endpoint: "{public}/auth"
    token_endpoint: "{internal}/token"
    jwks_uri: "{internal}/keys"
    userinfo_endpoint: "{internal}/userinfo"
    scopes: ["openid", "profile", "email"]
    allow_existing_users: true
    user_mapping_provider:
      config:
        localpart_template: "{{{{ user.email | localpart_from_email }}}}"
        display_name_template: "{{{{ user.name }}}}"
"#
    )
}

pub struct Started {
    pub endpoints: Endpoints,
    pub synapse_url: Url,
    pub shared_secret: String,
}

/// Host URLs of the federation stack.
pub struct FederationStarted {
    pub synapse_url: Url,
    pub conduit_url: Url,
    pub shared_secret: String,
}

/// A lone Conduit. With `registration_token`, registration asks for that token instead of
/// the dummy stage. `closed` turns registration through the client API off. Returns its
/// client URL.
pub async fn start_conduit(
    docker: &Docker,
    http: &reqwest::Client,
    run_id: &str,
    labels: &HashMap<String, String>,
    registration_token: Option<&str>,
    closed: bool,
) -> Result<Url> {
    let port = free_port()?;
    let url = loopback(port)?;
    let started = conduit::launch(
        docker,
        run_id,
        run_id,
        labels.clone(),
        &conduit::Options {
            host_port: Some(port),
            ca_pem: None,
            registration_token: registration_token.map(str::to_string),
            closed,
        },
    )
    .await?;
    conduit::wait_ready(docker, http, &started.container, &url).await?;
    Ok(url)
}

/// One Synapse and one Conduit that federate over TLS with certificates from
/// a per-run test CA. `synapse.test` and `conduit.test` resolve to the
/// servers through network aliases, and both servers verify certificates.
pub async fn start_federation(
    docker: &Docker,
    http: &reqwest::Client,
    run_id: &str,
    labels: &HashMap<String, String>,
) -> Result<FederationStarted> {
    let pki = Pki::generate(synapse::SERVER_NAME, conduit::SERVER_NAME)?;
    let synapse_port = free_port()?;
    let conduit_port = free_port()?;
    let synapse_url = loopback(synapse_port)?;
    let conduit_url = loopback(conduit_port)?;
    let shared_secret = random_token(48);

    let syn = synapse::launch_with(
        docker,
        run_id,
        run_id,
        labels.clone(),
        &Options {
            shared_secret: shared_secret.clone(),
            host_port: Some(synapse_port),
            mode: Mode::Plain,
            tls: Some(synapse::Tls {
                ca_pem: pki.ca_pem.clone(),
                cert_pem: pki.synapse.cert_pem.clone(),
                key_pem: pki.synapse.key_pem.clone(),
            }),
            rtc_service_url: None,
            ..Default::default()
        },
    )
    .await?;
    let con = conduit::launch(
        docker,
        run_id,
        run_id,
        labels.clone(),
        &conduit::Options {
            host_port: Some(conduit_port),
            ca_pem: Some(pki.ca_pem.clone()),
            registration_token: None,
            closed: false,
        },
    )
    .await?;
    conduit::launch_proxy(docker, run_id, run_id, labels.clone(), &pki.conduit).await?;
    synapse::wait_ready(docker, http, &syn.container, &synapse_url).await?;
    conduit::wait_ready(docker, http, &con.container, &conduit_url).await?;
    Ok(FederationStarted {
        synapse_url,
        conduit_url,
        shared_secret,
    })
}

/// Host URLs of a federation stack that also has LiveKit and the jwt service.
pub struct FederationRtcStarted {
    pub synapse_url: Url,
    pub conduit_url: Url,
    pub shared_secret: String,
    pub rtc: crate::rtc::Rtc,
    /// Conduit's own pair, when each server has one.
    pub conduit_rtc: Option<crate::rtc::Rtc>,
}

/// One Synapse and one Conduit on the run's network that federate over TLS with certificates
/// from a per-run test CA, like [`start_federation`], and additionally share one LiveKit and
/// jwt service that accepts OpenID tokens of both servers. `synapse.test` and `conduit.test`
/// resolve to the servers through network aliases, and both servers verify certificates.
///
/// With `split`, each server gets a LiveKit and jwt service of its own instead, each giving
/// full access to its own server's users only, as two homeservers with their own call servers
/// have it. Synapse advertises its own; Conduit advertises none.
pub async fn start_federation_rtc(
    docker: &Docker,
    http: &reqwest::Client,
    run_id: &str,
    labels: &HashMap<String, String>,
    split: bool,
) -> Result<FederationRtcStarted> {
    let pki = Pki::generate(synapse::SERVER_NAME, conduit::SERVER_NAME)?;
    let synapse_port = free_port()?;
    let conduit_port = free_port()?;
    let synapse_url = loopback(synapse_port)?;
    let conduit_url = loopback(conduit_port)?;
    let ports = crate::rtc::Ports {
        signal: free_port()?,
        tcp: free_port()?,
        udp: free_udp_port()?,
        jwt: free_port()?,
    };
    let jwt_url = loopback(ports.jwt)?;
    let shared_secret = random_token(48);

    let syn = synapse::launch_with(
        docker,
        run_id,
        run_id,
        labels.clone(),
        &Options {
            shared_secret: shared_secret.clone(),
            host_port: Some(synapse_port),
            mode: Mode::Plain,
            tls: Some(synapse::Tls {
                ca_pem: pki.ca_pem.clone(),
                cert_pem: pki.synapse.cert_pem.clone(),
                key_pem: pki.synapse.key_pem.clone(),
            }),
            rtc_service_url: Some(jwt_url.to_string()),
            public_base: Some(synapse_url.to_string()),
            ..Default::default()
        },
    )
    .await?;
    let con = conduit::launch(
        docker,
        run_id,
        run_id,
        labels.clone(),
        &conduit::Options {
            host_port: Some(conduit_port),
            ca_pem: Some(pki.ca_pem.clone()),
            registration_token: None,
            closed: false,
        },
    )
    .await?;
    conduit::launch_proxy(docker, run_id, run_id, labels.clone(), &pki.conduit).await?;
    // One jwt service for both server names, so calls work for users of either server, or
    // one per server.
    let full_access = if split {
        synapse::SERVER_NAME.to_owned()
    } else {
        format!("{},{}", synapse::SERVER_NAME, conduit::SERVER_NAME)
    };
    let rtc = crate::rtc::launch(
        docker,
        http,
        run_id,
        run_id,
        labels,
        ports,
        &pki.ca_pem,
        &full_access,
    )
    .await?;
    let conduit_rtc = if split {
        let ports = crate::rtc::Ports {
            signal: free_port()?,
            tcp: free_port()?,
            udp: free_udp_port()?,
            jwt: free_port()?,
        };
        Some(
            crate::rtc::launch(
                docker,
                http,
                run_id,
                &format!("{run_id}-conduit"),
                labels,
                ports,
                &pki.ca_pem,
                conduit::SERVER_NAME,
            )
            .await?,
        )
    } else {
        None
    };
    synapse::wait_ready(docker, http, &syn.container, &synapse_url).await?;
    conduit::wait_ready(docker, http, &con.container, &conduit_url).await?;
    Ok(FederationRtcStarted {
        synapse_url,
        conduit_url,
        shared_secret,
        rtc,
        conduit_rtc,
    })
}

/// A homeserver with LiveKit and the jwt service. Both servers get the TLS front the jwt
/// service needs for the OpenID check, signed by a per-run CA that the jwt service trusts.
/// Synapse also advertises the jwt service through `rtc/transports`; Conduit has no such
/// endpoint, so a client takes the jwt URL from its "Call server" setting.
pub async fn start_rtc(
    docker: &Docker,
    http: &reqwest::Client,
    run_id: &str,
    labels: &HashMap<String, String>,
    kind: crate::ServerKind,
) -> Result<RtcStarted> {
    let pki = Pki::generate(synapse::SERVER_NAME, conduit::SERVER_NAME)?;
    let server_port = free_port()?;
    let server_url = loopback(server_port)?;
    let ports = crate::rtc::Ports {
        signal: free_port()?,
        tcp: free_port()?,
        udp: free_udp_port()?,
        jwt: free_port()?,
    };
    let jwt_url = loopback(ports.jwt)?;
    let shared_secret = random_token(48);

    let container = match kind {
        crate::ServerKind::Synapse => {
            synapse::launch_with(
                docker,
                run_id,
                run_id,
                labels.clone(),
                &Options {
                    shared_secret: shared_secret.clone(),
                    host_port: Some(server_port),
                    mode: Mode::Plain,
                    tls: Some(synapse::Tls {
                        ca_pem: pki.ca_pem.clone(),
                        cert_pem: pki.synapse.cert_pem.clone(),
                        key_pem: pki.synapse.key_pem.clone(),
                    }),
                    rtc_service_url: Some(jwt_url.to_string()),
                    public_base: Some(server_url.to_string()),
                    ..Default::default()
                },
            )
            .await?
            .container
        }
        crate::ServerKind::Conduit => {
            let con = conduit::launch(
                docker,
                run_id,
                run_id,
                labels.clone(),
                &conduit::Options {
                    host_port: Some(server_port),
                    ca_pem: Some(pki.ca_pem.clone()),
                    registration_token: None,
                    closed: false,
                },
            )
            .await?;
            conduit::launch_proxy(docker, run_id, run_id, labels.clone(), &pki.conduit).await?;
            con.container
        }
    };
    let rtc = crate::rtc::launch(
        docker,
        http,
        run_id,
        run_id,
        labels,
        ports,
        &pki.ca_pem,
        kind.server_name(),
    )
    .await?;
    match kind {
        crate::ServerKind::Synapse => {
            synapse::wait_ready(docker, http, &container, &server_url).await?
        }
        crate::ServerKind::Conduit => {
            conduit::wait_ready(docker, http, &container, &server_url).await?
        }
    }
    Ok(RtcStarted {
        server_url,
        shared_secret,
        rtc,
    })
}

/// Host URLs of an RTC stack.
pub struct RtcStarted {
    pub server_url: Url,
    pub shared_secret: String,
    pub rtc: crate::rtc::Rtc,
}

fn loopback(port: u16) -> Result<Url> {
    Ok(Url::parse(&format!("http://127.0.0.1:{port}/"))?)
}

/// Synapse with Dex as its OIDC provider.
pub async fn start_sso(
    docker: &Docker,
    http: &reqwest::Client,
    run_id: &str,
    labels: &HashMap<String, String>,
) -> Result<Started> {
    let synapse_port = free_port()?;
    let dex_port = free_port()?;
    let client_secret = random_token(32);
    let shared_secret = random_token(48);
    let synapse_url = loopback(synapse_port)?;

    let dex = start_dex(
        docker,
        run_id,
        labels,
        dex_port,
        &format!("{synapse_url}_synapse/client/oidc/callback"),
        &client_secret,
    )
    .await?;
    let opts = Options {
        shared_secret: shared_secret.clone(),
        host_port: Some(synapse_port),
        mode: Mode::Sso {
            public_base: synapse_url.to_string(),
            provider: synapse_dex_provider(run_id, dex_port, &client_secret),
        },
        tls: None,
        rtc_service_url: None,
        ..Default::default()
    };
    let syn = synapse::launch_with(docker, run_id, run_id, labels.clone(), &opts).await?;
    let dex_url = Url::parse(&format!("{}/", dex_public(dex_port)))?;
    container::wait_http(
        docker,
        http,
        &dex,
        &dex_url.join(".well-known/openid-configuration")?,
        "Dex",
        READY_TIMEOUT,
    )
    .await?;
    synapse::wait_ready(docker, http, &syn.container, &synapse_url).await?;
    Ok(Started {
        endpoints: Endpoints {
            dex: Some(Url::parse(&dex_public(dex_port))?),
            mas: None,
            service_ports: vec![synapse_port, dex_port],
            ..Default::default()
        },
        synapse_url,
        shared_secret,
    })
}

/// What a Synapse sign-up stack asks of new users.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignUpKind {
    /// A registration token and the terms.
    Invite,
    /// A validated email address, with Mailpit catching the mail.
    Email,
    /// No registration through the client API at all.
    Closed,
}

pub fn mailpit_name(run_id: &str) -> String {
    format!("{run_id}-mailpit")
}

/// Starts Mailpit and returns its HTTP API on the host.
async fn start_mailpit(
    docker: &Docker,
    http: &reqwest::Client,
    run_id: &str,
    labels: &HashMap<String, String>,
) -> Result<Url> {
    let started = container::create_and_start(
        docker,
        Spec {
            name: mailpit_name(run_id),
            image: MAILPIT,
            env: vec![],
            cmd: None,
            labels: labels.clone(),
            network: run_id.to_string(),
            port: Some(Port {
                container: MAILPIT_HTTP_PORT,
                host: None,
            }),
            files_dir: "/".to_string(),
            files: vec![],
            aliases: Vec::new(),
            extra_ports: Vec::new(),
            join_network_of: None,
        },
    )
    .await?;
    let port = started.host_port.expect("port was requested");
    let url = loopback(port)?;
    container::wait_http(
        docker,
        http,
        &started.container,
        &url.join("readyz")?,
        "Mailpit",
        READY_TIMEOUT,
    )
    .await?;
    Ok(url)
}

/// The Synapse options of a sign-up stack. `public_base` is where the host reaches Synapse.
fn sign_up_options(
    run_id: &str,
    kind: SignUpKind,
    shared_secret: &str,
    port: u16,
    public_base: &Url,
) -> Options {
    let sign_up = match kind {
        SignUpKind::Invite => synapse::SignUp {
            token: true,
            terms: true,
            ..Default::default()
        },
        SignUpKind::Email => synapse::SignUp {
            email: Some(synapse::Smtp {
                host: mailpit_name(run_id),
                port: MAILPIT_SMTP_PORT,
            }),
            ..Default::default()
        },
        SignUpKind::Closed => synapse::SignUp {
            closed: true,
            ..Default::default()
        },
    };
    Options {
        shared_secret: shared_secret.to_string(),
        host_port: Some(port),
        sign_up,
        public_base: Some(public_base.to_string()),
        ..Default::default()
    }
}

/// Synapse whose registration needs a token and the terms, an email address, or is closed.
/// Shared-secret registration stays on. The email stack adds Mailpit on the run network.
pub async fn start_sign_up(
    docker: &Docker,
    http: &reqwest::Client,
    run_id: &str,
    labels: &HashMap<String, String>,
    kind: SignUpKind,
) -> Result<Started> {
    let synapse_port = free_port()?;
    let synapse_url = loopback(synapse_port)?;
    let shared_secret = random_token(48);
    // Synapse checks nothing about the SMTP host at start, but Mailpit goes first so the
    // first mail finds it.
    let mailpit = if kind == SignUpKind::Email {
        Some(start_mailpit(docker, http, run_id, labels).await?)
    } else {
        None
    };
    let opts = sign_up_options(run_id, kind, &shared_secret, synapse_port, &synapse_url);
    let syn = synapse::launch_with(docker, run_id, run_id, labels.clone(), &opts).await?;
    synapse::wait_ready(docker, http, &syn.container, &synapse_url).await?;
    Ok(Started {
        endpoints: Endpoints {
            mailpit,
            service_ports: vec![synapse_port],
            ..Default::default()
        },
        synapse_url,
        shared_secret,
    })
}

/// The text of a top-level YAML block (`key:` and its indented body).
pub fn top_level_block(yaml: &str, key: &str) -> Option<String> {
    let head = format!("{key}:");
    let mut out = String::new();
    let mut inside = false;
    for line in yaml.lines() {
        let top = !line.is_empty() && !line.starts_with(' ') && !line.starts_with('-');
        if top {
            inside = line.trim_end() == head;
        }
        if inside {
            out.push_str(line);
            out.push('\n');
        }
    }
    (!out.is_empty()).then_some(out)
}

struct MasConfig<'a> {
    run_id: &'a str,
    public_base: &'a str,
    postgres_password: &'a str,
    secrets_block: &'a str,
    synapse_secret: &'a str,
    dex_port: u16,
    dex_client_secret: &'a str,
}

fn mas_yaml(c: &MasConfig<'_>) -> String {
    let MasConfig {
        run_id,
        public_base,
        postgres_password,
        secrets_block,
        synapse_secret,
        dex_port,
        dex_client_secret,
    } = c;
    let dex_public = dex_public(*dex_port);
    let dex_internal = dex_internal(run_id);
    format!(
        r#"http:
  listeners:
    - name: web
      resources:
        - name: discovery
        - name: human
        - name: oauth
        - name: compat
        - name: graphql
        - name: assets
        - name: health
      binds:
        - address: "0.0.0.0:8080"
  trusted_proxies:
    - 127.0.0.1/8
  public_base: "{public_base}"
  issuer: "{public_base}"
database:
  uri: "postgresql://mas:{postgres_password}@{run_id}-pg/mas"
email:
  from: '"Authentication Service" <root@localhost>'
  reply_to: '"Authentication Service" <root@localhost>'
  transport: blackhole
{secrets_block}passwords:
  enabled: true
  schemes:
    - version: 1
      algorithm: argon2id
  minimum_complexity: 0
account:
  password_registration_enabled: true
  password_registration_email_required: false
  email_change_allowed: false
  displayname_change_allowed: true
# Tests log in many times from one address, and some of them on purpose with
# a wrong password.
rate_limiting:
  login:
    per_ip:
      burst: 100000
      per_second: 1000
    per_account:
      burst: 100000
      per_second: 1000
  registration:
    burst: 100000
    per_second: 1000
experimental:
  access_token_ttl: {MAS_ACCESS_TOKEN_TTL_SECS}
matrix:
  kind: synapse
  homeserver: "{server}"
  secret: "{synapse_secret}"
  endpoint: "http://{run_id}-synapse:8008/"
upstream_oauth2:
  providers:
    - id: {MAS_DEX_PROVIDER_ID}
      human_name: Dex
      issuer: "{dex_public}"
      client_id: {DEX_CLIENT_ID}
      client_secret: "{dex_client_secret}"
      token_endpoint_auth_method: client_secret_basic
      discovery_mode: disabled
      authorization_endpoint: "{dex_public}/auth"
      token_endpoint: "{dex_internal}/token"
      jwks_uri: "{dex_internal}/keys"
      userinfo_endpoint: "{dex_internal}/userinfo"
      scope: "openid profile email"
      claims_imports:
        localpart:
          action: require
          template: "{{{{ user.name }}}}"
        displayname:
          action: suggest
          template: "{{{{ user.name }}}}"
        email:
          action: suggest
          template: "{{{{ user.email }}}}"
          set_email_verification: always
"#,
        server = synapse::SERVER_NAME
    )
}

pub fn pg_name(run_id: &str) -> String {
    format!("{run_id}-pg")
}

pub fn mas_name(run_id: &str) -> String {
    format!("{run_id}-mas")
}

/// The readiness probe of the Postgres container. It asks over TCP: the image starts a temporary
/// server on its unix socket only, runs its init, stops it and starts the real one. A probe over
/// the socket passes during that init, MAS then meets a server that is not there yet or goes
/// away, and the stack fails to start under load.
const PG_READY: [&str; 7] = ["pg_isready", "-h", "127.0.0.1", "-U", "mas", "-d", "mas"];

async fn wait_postgres(docker: &Docker, run_id: &str) -> Result<()> {
    let name = pg_name(run_id);
    let deadline = std::time::Instant::now() + READY_TIMEOUT;
    loop {
        if let Ok((0, _)) = container::exec(docker, &name, &PG_READY).await {
            return Ok(());
        }
        if std::time::Instant::now() >= deadline {
            let logs = container::tail_logs(docker, &name).await;
            return Err(Error::Timeout(format!(
                "Postgres did not become ready. Log tail:\n{logs}"
            )));
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

/// Postgres, MAS, Synapse delegating to MAS, and Dex as a MAS upstream.
pub async fn start_mas(
    docker: &Docker,
    http: &reqwest::Client,
    run_id: &str,
    labels: &HashMap<String, String>,
) -> Result<Started> {
    let synapse_port = free_port()?;
    let dex_port = free_port()?;
    let mas_port = free_port()?;
    let pg_password = random_token(24);
    let synapse_secret = random_token(32);
    let dex_client_secret = random_token(32);
    let synapse_url = loopback(synapse_port)?;
    let mas_url = loopback(mas_port)?;

    // Fresh signing and encryption keys from MAS itself.
    let generated = container::run_once(
        docker,
        Spec {
            name: format!("{run_id}-mas-gen"),
            image: MAS,
            env: vec![],
            cmd: Some(vec!["config".into(), "generate".into()]),
            labels: labels.clone(),
            network: run_id.to_string(),
            port: None,
            files_dir: "/".to_string(),
            files: vec![],
            aliases: Vec::new(),
            extra_ports: Vec::new(),
            join_network_of: None,
        },
    )
    .await?;
    let secrets_block = top_level_block(&generated, "secrets")
        .ok_or_else(|| Error::Other("mas-cli config generate printed no secrets".into()))?;

    container::create_and_start(
        docker,
        Spec {
            name: pg_name(run_id),
            image: POSTGRES,
            env: vec![
                "POSTGRES_USER=mas".into(),
                format!("POSTGRES_PASSWORD={pg_password}"),
                "POSTGRES_DB=mas".into(),
                "POSTGRES_INITDB_ARGS=--encoding=UTF8 --lc-collate=C --lc-ctype=C".into(),
            ],
            cmd: Some(vec!["postgres".into(), "-c".into(), "fsync=off".into()]),
            labels: labels.clone(),
            network: run_id.to_string(),
            port: None,
            files_dir: "/".to_string(),
            files: vec![],
            aliases: Vec::new(),
            extra_ports: Vec::new(),
            join_network_of: None,
        },
    )
    .await?;

    let dex = start_dex(
        docker,
        run_id,
        labels,
        dex_port,
        &format!("{mas_url}upstream/callback/{MAS_DEX_PROVIDER_ID}"),
        &dex_client_secret,
    )
    .await?;

    wait_postgres(docker, run_id).await?;
    let mas_cfg = mas_yaml(&MasConfig {
        run_id,
        public_base: mas_url.as_str(),
        postgres_password: &pg_password,
        secrets_block: &secrets_block,
        synapse_secret: &synapse_secret,
        dex_port,
        dex_client_secret: &dex_client_secret,
    });
    let mas = container::create_and_start(
        docker,
        Spec {
            name: mas_name(run_id),
            image: MAS,
            env: vec!["MAS_CONFIG=/etc/mas/config.yaml".into()],
            cmd: Some(vec!["server".into()]),
            labels: labels.clone(),
            network: run_id.to_string(),
            port: Some(Port {
                container: MAS_PORT,
                host: Some(mas_port),
            }),
            files_dir: "/etc".to_string(),
            files: vec![("mas/config.yaml".to_string(), mas_cfg)],
            aliases: Vec::new(),
            extra_ports: Vec::new(),
            join_network_of: None,
        },
    )
    .await?
    .container;

    let shared_secret = random_token(48);
    let opts = Options {
        shared_secret: shared_secret.clone(),
        host_port: Some(synapse_port),
        mode: Mode::Mas {
            public_base: synapse_url.to_string(),
            endpoint: format!("http://{}:8080/", mas_name(run_id)),
            secret: synapse_secret,
        },
        tls: None,
        rtc_service_url: None,
        ..Default::default()
    };
    let syn = synapse::launch_with(docker, run_id, run_id, labels.clone(), &opts).await?;

    container::wait_http(
        docker,
        http,
        &mas,
        &mas_url.join("health")?,
        "MAS",
        READY_TIMEOUT,
    )
    .await?;
    let dex_url = Url::parse(&format!("{}/", dex_public(dex_port)))?;
    container::wait_http(
        docker,
        http,
        &dex,
        &dex_url.join(".well-known/openid-configuration")?,
        "Dex",
        READY_TIMEOUT,
    )
    .await?;
    synapse::wait_ready(docker, http, &syn.container, &synapse_url).await?;
    Ok(Started {
        endpoints: Endpoints {
            dex: Some(Url::parse(&dex_public(dex_port))?),
            mas: Some(mas_url),
            service_ports: vec![synapse_port, dex_port, mas_port],
            ..Default::default()
        },
        synapse_url,
        shared_secret,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn postgres_is_probed_over_tcp() {
        let at = PG_READY.iter().position(|a| *a == "-h").unwrap();
        assert_eq!(PG_READY[at + 1], "127.0.0.1");
    }

    #[test]
    fn secrets_block_is_cut_out() {
        let y = "http:\n  a: 1\nsecrets:\n  encryption: ab\n  keys:\n  - key: |\n      X\npasswords:\n  enabled: true\n";
        let b = top_level_block(y, "secrets").unwrap();
        assert!(b.starts_with("secrets:\n"));
        assert!(b.contains("key: |"));
        assert!(!b.contains("passwords"));
        assert!(top_level_block(y, "nope").is_none());
    }

    #[test]
    fn mas_config_uses_public_base_and_internal_names() {
        let y = mas_yaml(&MasConfig {
            run_id: "run",
            public_base: "http://127.0.0.1:5000/",
            postgres_password: "pw",
            secrets_block: "secrets:\n  encryption: ab\n",
            synapse_secret: "sy",
            dex_port: 6000,
            dex_client_secret: "dx",
        });
        assert!(y.contains("public_base: \"http://127.0.0.1:5000/\""));
        assert!(y.contains("postgresql://mas:pw@run-pg/mas"));
        assert!(y.contains("endpoint: \"http://run-synapse:8008/\""));
        assert!(y.contains("token_endpoint: \"http://run-dex:5556/dex/token\""));
        assert!(y.contains("authorization_endpoint: \"http://127.0.0.1:6000/dex/auth\""));
        assert!(y.contains("userinfo_endpoint: \"http://run-dex:5556/dex/userinfo\""));
        assert!(y.contains("discovery_mode: disabled"));
        assert!(y.contains("access_token_ttl: 60"));
        assert!(y.contains("\nsecrets:\n  encryption: ab\npasswords:"));
    }

    #[test]
    fn sign_up_stacks_ask_for_what_their_name_says() {
        let base = Url::parse("http://127.0.0.1:7000/").unwrap();
        let invite = sign_up_options("run", SignUpKind::Invite, "s", 7000, &base);
        assert!(invite.sign_up.token && invite.sign_up.terms && !invite.sign_up.closed);
        assert!(invite.sign_up.email.is_none());
        assert_eq!(
            invite.public_base.as_deref(),
            Some("http://127.0.0.1:7000/")
        );
        assert_eq!(invite.host_port, Some(7000));

        let email = sign_up_options("run", SignUpKind::Email, "s", 7000, &base);
        let smtp = email.sign_up.email.as_ref().unwrap();
        assert_eq!((smtp.host.as_str(), smtp.port), ("run-mailpit", 1025));
        assert!(!email.sign_up.token && !email.sign_up.terms);

        let closed = sign_up_options("run", SignUpKind::Closed, "s", 7000, &base);
        assert!(closed.sign_up.closed);
        let y = synapse::homeserver_yaml_for(&closed);
        assert!(y.contains("enable_registration: false\n"));
        assert!(y.contains("registration_shared_secret: \"s\"\n"));
    }

    #[test]
    fn dex_provider_uses_public_and_internal_urls() {
        let y = synapse_dex_provider("run", 4000, "sec");
        assert!(y.contains("issuer: \"http://127.0.0.1:4000/dex\""));
        assert!(y.contains("token_endpoint: \"http://run-dex:5556/dex/token\""));
        assert!(y.contains("discover: false"));
        assert!(y.contains("{{ user.email | localpart_from_email }}"));
    }
}
