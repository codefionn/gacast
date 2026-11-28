//! Synapse stack: generated config, image pull, container start.

use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD_NO_PAD;
use bollard::Docker;
use rand::Rng;

use crate::container::{self, Image, Port, Spec};
use crate::{Error, Result};

pub use crate::container::tail_logs;

pub const IMAGE: &str = "docker.io/matrixdotorg/synapse";
pub const TAG: &str = "v1.164.2";
pub const SERVER_NAME: &str = "synapse.test";
pub const PORT: &str = "8008/tcp";
pub const PINNED: Image = Image {
    name: IMAGE,
    tag: TAG,
};
const READY_TIMEOUT: Duration = Duration::from_secs(90);

pub fn random_token(len: usize) -> String {
    const CHARS: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let mut rng = rand::rng();
    (0..len)
        .map(|_| CHARS[rng.random_range(0..CHARS.len())] as char)
        .collect()
}

/// A Synapse signing key line: `ed25519 <version> <unpadded base64 seed>`.
pub fn signing_key() -> String {
    let seed: [u8; 32] = rand::random();
    format!(
        "ed25519 a_{} {}\n",
        random_token(4),
        STANDARD_NO_PAD.encode(seed)
    )
}

/// How the server authenticates users.
#[derive(Clone, Debug, Default)]
pub enum Mode {
    /// Password login and registration through Synapse itself.
    #[default]
    Plain,
    /// Synapse also offers one OIDC provider.
    Sso {
        /// Where the host browser reaches Synapse (the OIDC callback).
        public_base: String,
        provider: String,
    },
    /// Matrix Authentication Service owns login and registration.
    Mas {
        public_base: String,
        endpoint: String,
        secret: String,
    },
}

/// Everything that varies between the Synapse stacks.
#[derive(Clone, Debug, Default)]
pub struct Options {
    pub shared_secret: String,
    /// Fixed host port, or `None` for a random one.
    pub host_port: Option<u16>,
    pub mode: Mode,
    /// Federation over TLS on 8448, trusting the run's test CA.
    pub tls: Option<Tls>,
    /// URL of the lk-jwt-service as clients reach it. Turns on MatrixRTC focus discovery
    /// (MSC4143): `rtc/transports` lists it as the `livekit` service.
    pub rtc_service_url: Option<String>,
    /// What the client registration API asks for. Ignored with `Mode::Mas`.
    pub sign_up: SignUp,
    /// `public_baseurl` in `Mode::Plain`, where the host browser reaches Synapse. Terms
    /// links and email validation links point there. The other modes carry their own.
    pub public_base: Option<String>,
}

/// What `POST /_matrix/client/v3/register` asks of a new user. The default is open
/// registration with only the dummy stage. Shared-secret registration stays on in every
/// variant.
#[derive(Clone, Debug, Default)]
pub struct SignUp {
    /// `enable_registration: false`: the client API refuses with 403 `M_FORBIDDEN`.
    pub closed: bool,
    /// `registration_requires_token`: every flow starts with `m.login.registration_token`.
    pub token: bool,
    /// `user_consent` with `require_at_registration`: every flow has `m.login.terms`.
    /// Needs [`Options::public_base`] for the policy link.
    pub terms: bool,
    /// `registrations_require_3pid: [email]`, with mail going out over plain SMTP.
    /// Needs [`Options::public_base`] for the validation link.
    pub email: Option<Smtp>,
}

/// An SMTP server on the run network, without TLS or authentication.
#[derive(Clone, Debug)]
pub struct Smtp {
    pub host: String,
    pub port: u16,
}

/// Version and name of the terms a [`SignUp::terms`] server asks new users to accept.
pub const TERMS_VERSION: &str = "1.0";
pub const TERMS_NAME: &str = "Terms of Service";
/// Sender of the validation mails of a [`SignUp::email`] server.
pub const MAIL_FROM: &str = "noreply@synapse.test";
/// Directory of the consent templates inside the container.
const CONSENT_DIR: &str = "/data/consent";

/// The policy page Synapse serves under `/_matrix/consent`. Jinja, not `format!`.
const CONSENT_TEMPLATE: &str = r#"<!doctype html>
<html lang="en">
<head><meta charset="utf-8"><title>Terms of Service</title></head>
<body>
<h1>Terms of Service {{ version }}</h1>
<p>This is a throwaway test server. Accounts and messages disappear when the test ends.</p>
{% if has_consented %}
<p>You have agreed to these terms.</p>
{% elif not public_version %}
<form method="post" action="consent">
  <input type="hidden" name="v" value="{{ version }}">
  <input type="hidden" name="u" value="{{ user }}">
  <input type="hidden" name="h" value="{{ userhmac }}">
  <input type="submit" value="Accept">
</form>
{% endif %}
</body>
</html>
"#;
const CONSENT_SUCCESS: &str = r#"<!doctype html>
<html lang="en">
<head><meta charset="utf-8"><title>Terms accepted</title></head>
<body><p>Thank you for accepting the terms.</p></body>
</html>
"#;

/// PEM material for the federation listener of the federation stack.
#[derive(Clone, Debug)]
pub struct Tls {
    /// The test CA that signed every server certificate of the run.
    pub ca_pem: String,
    pub cert_pem: String,
    pub key_pem: String,
}

/// Container port of the TLS federation listener.
pub const FEDERATION_PORT: u16 = 8448;

/// `homeserver.yaml` for the plain password stack.
pub fn homeserver_yaml(shared_secret: &str) -> String {
    homeserver_yaml_for(&Options {
        shared_secret: shared_secret.to_string(),
        ..Default::default()
    })
}

/// `homeserver.yaml` for a throwaway test server.
pub fn homeserver_yaml_for(opts: &Options) -> String {
    let registration = match &opts.mode {
        Mode::Mas { .. } => String::new(),
        _ => registration_yaml(&opts.shared_secret, &opts.sign_up),
    };
    let extra = match &opts.mode {
        // With a public base the client listener also serves `/.well-known/matrix/client`
        // pointing at it, so a client given the loopback URL discovers the server instead
        // of falling back after a 404.
        Mode::Plain => opts
            .public_base
            .as_ref()
            .map_or_else(String::new, |base| {
                format!("public_baseurl: \"{base}\"\nserve_server_wellknown: true\n")
            }),
        Mode::Sso {
            public_base,
            provider,
        } => format!("public_baseurl: \"{public_base}\"\n{provider}"),
        Mode::Mas {
            public_base,
            endpoint,
            secret,
        } => format!(
            "public_baseurl: \"{public_base}\"\nmatrix_authentication_service:\n  enabled: true\n  endpoint: \"{endpoint}\"\n  secret: \"{secret}\"\n"
        ),
    };
    // QR login (MSC4108) needs the rendezvous endpoint, which Synapse serves
    // only next to MAS.
    let qr = match &opts.mode {
        Mode::Mas { .. } => "  msc4108_enabled: true\n",
        _ => "",
    };
    // Certificate checks stay on (Synapse's default). The test CA is added to
    // the trust list instead.
    let (tls_listener, tls_files) = if opts.tls.is_some() {
        (
            format!(
                "  - port: {FEDERATION_PORT}\n    tls: true\n    type: http\n    x_forwarded: false\n    bind_addresses: [\"0.0.0.0\"]\n    resources:\n      - names: [federation]\n        compress: false\n"
            ),
            "tls_certificate_path: /data/tls.crt\ntls_private_key_path: /data/tls.key\nfederation_verify_certificates: true\nfederation_custom_ca_list:\n  - /data/ca.pem\n# The other server sits on a private address of the run network, which\n# Synapse refuses by default. This is about addresses, not certificates.\nip_range_blacklist: []\nfederation_ip_range_blacklist: []\n",
        )
    } else {
        (String::new(), "")
    };
    let rtc = opts.rtc_service_url.as_ref().map_or_else(String::new, |url| {
        format!(
            "matrix_rtc:\n  transports:\n    - type: livekit\n      livekit_service_url: \"{url}\"\n"
        )
    });
    let rtc_flag = if opts.rtc_service_url.is_some() {
        "  msc4143_enabled: true\n"
    } else {
        ""
    };
    // The policy page that the terms stage links to.
    let resources = if opts.sign_up.terms && !matches!(opts.mode, Mode::Mas { .. }) {
        "client, federation, consent"
    } else {
        "client, federation"
    };
    format!(
        r#"server_name: "{SERVER_NAME}"
pid_file: /data/homeserver.pid
listeners:
  - port: 8008
    tls: false
    type: http
    x_forwarded: false
    bind_addresses: ["0.0.0.0"]
    resources:
      - names: [{resources}]
        compress: false
{tls_listener}{tls_files}database:
  name: sqlite3
  args:
    database: /data/homeserver.db
media_store_path: /data/media_store
# URL previews (`preview_url`). The test pages sit on the run's private network, which the
# blacklist would refuse, so the private ranges are allowed back in.
url_preview_enabled: true
url_preview_ip_range_blacklist:
  - "127.0.0.0/8"
  - "169.254.0.0/16"
url_preview_ip_range_whitelist:
  - "10.0.0.0/8"
  - "172.16.0.0/12"
  - "192.168.0.0/16"
signing_key_path: /data/signing.key
trusted_key_servers: []
suppress_key_server_warning: true
report_stats: false
{registration}experimental_features:
  msc3575_enabled: true
  # Dehydrated devices (MSC3814).
  msc3814_enabled: true
{rtc_flag}{qr}# Delayed events (MSC4140), which calls use to leave when a client vanishes.
max_event_delay_duration: 24h
{rtc}rc_message:
  per_second: 1000
  burst_count: 100000
rc_registration:
  per_second: 1000
  burst_count: 100000
rc_login:
  address:
    per_second: 1000
    burst_count: 100000
  account:
    per_second: 1000
    burst_count: 100000
  failed_attempts:
    per_second: 1000
    burst_count: 100000
rc_joins:
  local:
    per_second: 1000
    burst_count: 100000
  remote:
    per_second: 1000
    burst_count: 100000
rc_invites:
  per_room:
    per_second: 1000
    burst_count: 100000
  per_user:
    per_second: 1000
    burst_count: 100000
  per_issuer:
    per_second: 1000
    burst_count: 100000
rc_3pid_validation:
  per_second: 1000
  burst_count: 100000
rc_presence:
  per_user:
    per_second: 1000
    burst_count: 100000
# Synapse denies every directory publication by default; tests publish rooms.
room_list_publication_rules:
  - action: allow
rc_room_creation:
  per_second: 1000
  burst_count: 100000
rc_joins_per_room:
  per_second: 1000
  burst_count: 100000
rc_media_create:
  per_second: 1000
  burst_count: 100000
rc_profile:
  per_second: 1000
  burst_count: 100000
rc_user_directory:
  per_second: 1000
  burst_count: 100000
rc_key_requests:
  per_second: 1000
  burst_count: 100000
rc_delayed_event_mgmt:
  per_second: 1000
  burst_count: 100000
rc_reports:
  per_second: 1000
  burst_count: 100000
rc_admin_redaction:
  per_second: 1000
  burst_count: 100000
{extra}"#
    )
}

/// The registration part of `homeserver.yaml` for the modes where Synapse owns accounts.
fn registration_yaml(shared_secret: &str, sign_up: &SignUp) -> String {
    let mut y = format!(
        "registration_shared_secret: \"{shared_secret}\"\nenable_registration: {}\nenable_registration_without_verification: true\n",
        !sign_up.closed
    );
    if sign_up.token {
        y.push_str("registration_requires_token: true\n");
    }
    if sign_up.terms {
        // The consent resource signs its links with the form secret and refuses to start
        // without one.
        y.push_str(&format!(
            "form_secret: \"{}\"\nuser_consent:\n  template_dir: {CONSENT_DIR}\n  version: \"{TERMS_VERSION}\"\n  policy_name: \"{TERMS_NAME}\"\n  require_at_registration: true\n",
            random_token(32)
        ));
    }
    if let Some(smtp) = &sign_up.email {
        y.push_str(&format!(
            r#"registrations_require_3pid:
  - email
email:
  smtp_host: "{host}"
  smtp_port: {port}
  enable_tls: false
  force_tls: false
  require_transport_security: false
  notif_from: "gacast testbed <{MAIL_FROM}>"
  app_name: gacast testbed
  enable_notifs: false
"#,
            host = smtp.host,
            port = smtp.port,
        ));
    }
    y
}

/// Tar archive with the files Synapse reads from `/data`.
pub fn config_tar(shared_secret: &str) -> Result<Vec<u8>> {
    config_tar_for(&Options {
        shared_secret: shared_secret.to_string(),
        ..Default::default()
    })
}

fn files(opts: &Options) -> Vec<(String, String)> {
    let mut files = vec![
        ("homeserver.yaml".to_string(), homeserver_yaml_for(opts)),
        ("signing.key".to_string(), signing_key()),
    ];
    if opts.sign_up.terms && !matches!(opts.mode, Mode::Mas { .. }) {
        let dir = CONSENT_DIR.trim_start_matches("/data/");
        files.push((
            format!("{dir}/en/{TERMS_VERSION}.html"),
            CONSENT_TEMPLATE.to_string(),
        ));
        files.push((
            format!("{dir}/en/success.html"),
            CONSENT_SUCCESS.to_string(),
        ));
    }
    if let Some(tls) = &opts.tls {
        files.push(("ca.pem".to_string(), tls.ca_pem.clone()));
        files.push(("tls.crt".to_string(), tls.cert_pem.clone()));
        files.push(("tls.key".to_string(), tls.key_pem.clone()));
    }
    files
}

pub fn config_tar_for(opts: &Options) -> Result<Vec<u8>> {
    let mut builder = tar::Builder::new(Vec::new());
    for (name, body) in files(opts) {
        let mut h = tar::Header::new_gnu();
        h.set_size(body.len() as u64);
        h.set_mode(0o644);
        h.set_mtime(0);
        h.set_cksum();
        builder
            .append_data(&mut h, name, body.as_bytes())
            .map_err(|e| Error::Other(format!("building config tar: {e}")))?;
    }
    builder
        .into_inner()
        .map_err(|e| Error::Other(format!("building config tar: {e}")))
}

pub async fn pull_if_missing(docker: &Docker) -> Result<()> {
    container::pull_image(docker, PINNED).await
}

pub struct Started {
    pub container: String,
    pub host_port: u16,
}

/// Create, configure and start the plain Synapse container on `network`.
pub async fn launch(
    docker: &Docker,
    run_id: &str,
    network: &str,
    labels: std::collections::HashMap<String, String>,
    shared_secret: &str,
) -> Result<Started> {
    launch_with(
        docker,
        run_id,
        network,
        labels,
        &Options {
            shared_secret: shared_secret.to_string(),
            ..Default::default()
        },
    )
    .await
}

/// Container name of the Synapse of a run.
pub fn container_name(run_id: &str) -> String {
    format!("{run_id}-synapse")
}

pub async fn launch_with(
    docker: &Docker,
    run_id: &str,
    network: &str,
    labels: std::collections::HashMap<String, String>,
    opts: &Options,
) -> Result<Started> {
    let spec = Spec {
        name: container_name(run_id),
        image: PINNED,
        env: vec![
            "SYNAPSE_CONFIG_PATH=/data/homeserver.yaml".to_string(),
            format!("SYNAPSE_SERVER_NAME={SERVER_NAME}"),
            "SYNAPSE_REPORT_STATS=no".to_string(),
            // The image would drop to uid 991 without chowning the uploaded
            // /data. The container is throwaway, so run as its own root.
            "UID=0".to_string(),
            "GID=0".to_string(),
        ],
        cmd: None,
        labels,
        network: network.to_string(),
        port: Some(Port {
            container: PORT,
            host: opts.host_port,
        }),
        files_dir: "/data".to_string(),
        files: files(opts),
        aliases: if opts.tls.is_some() {
            vec![SERVER_NAME.to_string()]
        } else {
            Vec::new()
        },
        extra_ports: Vec::new(),
        join_network_of: None,
    };
    let started = container::create_and_start(docker, spec).await?;
    Ok(Started {
        container: started.container,
        host_port: started.host_port.expect("port was requested"),
    })
}

/// Poll `/_matrix/client/versions` until Synapse answers.
pub async fn wait_ready(
    docker: &Docker,
    http: &reqwest::Client,
    container: &str,
    base: &url::Url,
) -> Result<()> {
    let url = base.join("_matrix/client/versions")?;
    container::wait_http(docker, http, container, &url, "Synapse", READY_TIMEOUT).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yaml_is_valid_and_complete() {
        let y = homeserver_yaml("s3cret");
        assert!(y.contains("registration_shared_secret: \"s3cret\""));
        assert!(y.contains("enable_registration_without_verification: true"));
        assert!(y.contains("msc3575_enabled: true"));
        assert!(y.contains("\n  msc3814_enabled: true\n"));
        assert!(y.contains("name: sqlite3"));
        assert!(y.contains("report_stats: false"));
        assert!(y.contains("rc_room_creation:"));
        assert!(y.contains("room_list_publication_rules:"));
        assert!(y.contains("rc_joins_per_room:"));
    }

    #[test]
    fn the_rtc_service_url_turns_on_focus_discovery_and_delayed_events_are_always_on() {
        let plain = homeserver_yaml("s");
        assert!(plain.contains("max_event_delay_duration: 24h\n"));
        assert!(!plain.contains("msc4143_enabled"));
        assert!(!plain.contains("matrix_rtc"));
        let y = homeserver_yaml_for(&Options {
            shared_secret: "s".into(),
            rtc_service_url: Some("http://127.0.0.1:9/".into()),
            ..Default::default()
        });
        assert!(y.contains("  msc4143_enabled: true\n"));
        assert!(y.contains(
            "matrix_rtc:\n  transports:\n    - type: livekit\n      livekit_service_url: \"http://127.0.0.1:9/\"\n"
        ));
        // The flag sits under experimental_features, the delay and the transports at the top.
        assert!(y.contains("\nmatrix_rtc:\n"));
        assert!(y.contains("\nmax_event_delay_duration: 24h\n"));
    }

    #[test]
    fn sso_and_mas_modes_change_the_yaml() {
        let plain = homeserver_yaml("s");
        assert!(!plain.contains("oidc_providers"));
        assert!(!plain.contains("matrix_authentication_service"));

        let sso = homeserver_yaml_for(&Options {
            shared_secret: "s".into(),
            host_port: Some(1),
            mode: Mode::Sso {
                public_base: "http://127.0.0.1:1/".into(),
                provider: "oidc_providers:\n  - idp_id: dex\n".into(),
            },
            tls: None,
            rtc_service_url: None,
            ..Default::default()
        });
        assert!(sso.contains("public_baseurl: \"http://127.0.0.1:1/\""));
        assert!(sso.contains("idp_id: dex"));
        assert!(sso.contains("enable_registration: true"));

        let mas = homeserver_yaml_for(&Options {
            shared_secret: "s".into(),
            host_port: None,
            mode: Mode::Mas {
                public_base: "http://127.0.0.1:2/".into(),
                endpoint: "http://mas:8080/".into(),
                secret: "m4s".into(),
            },
            tls: None,
            rtc_service_url: None,
            ..Default::default()
        });
        assert!(mas.contains("matrix_authentication_service:\n  enabled: true"));
        assert!(mas.contains("secret: \"m4s\""));
        assert!(mas.contains("msc4108_enabled: true"));
        assert!(!plain.contains("msc4108"));
        assert!(!sso.contains("msc4108"));
        assert!(!mas.contains("registration_shared_secret"));
        assert!(!mas.contains("enable_registration"));
    }

    #[test]
    fn tls_adds_the_listener_ca_and_files_but_keeps_verification_on() {
        let tls = Tls {
            ca_pem: "ca".into(),
            cert_pem: "cert".into(),
            key_pem: "key".into(),
        };
        let opts = Options {
            shared_secret: "s".into(),
            tls: Some(tls),
            ..Default::default()
        };
        let y = homeserver_yaml_for(&opts);
        assert!(y.contains("port: 8448\n    tls: true"));
        assert!(y.contains("federation_custom_ca_list:\n  - /data/ca.pem"));
        assert!(y.contains("federation_verify_certificates: true"));
        let names: Vec<_> = files(&opts).into_iter().map(|f| f.0).collect();
        assert_eq!(
            names,
            [
                "homeserver.yaml",
                "signing.key",
                "ca.pem",
                "tls.crt",
                "tls.key"
            ]
        );
        let plain = homeserver_yaml("s");
        assert!(!plain.contains("8448"));
        assert!(!plain.contains("federation_custom_ca_list"));
    }

    fn sign_up(sign_up: SignUp, public_base: Option<&str>) -> Options {
        Options {
            shared_secret: "s".into(),
            sign_up,
            public_base: public_base.map(str::to_string),
            ..Default::default()
        }
    }

    #[test]
    fn default_sign_up_is_open_registration_without_extras() {
        let y = homeserver_yaml("s");
        assert!(y.contains("enable_registration: true\n"));
        assert!(y.contains("names: [client, federation]\n"));
        for absent in [
            "registration_requires_token",
            "user_consent",
            "form_secret",
            "registrations_require_3pid",
            "email:",
            "public_baseurl",
        ] {
            assert!(!y.contains(absent), "{absent} in the default config");
        }
    }

    #[test]
    fn closed_sign_up_keeps_the_shared_secret() {
        let y = homeserver_yaml_for(&sign_up(
            SignUp {
                closed: true,
                ..Default::default()
            },
            None,
        ));
        assert!(y.contains("enable_registration: false\n"));
        assert!(y.contains("registration_shared_secret: \"s\"\n"));
    }

    #[test]
    fn token_and_terms_add_their_settings_the_consent_resource_and_templates() {
        let opts = sign_up(
            SignUp {
                token: true,
                terms: true,
                ..Default::default()
            },
            Some("http://127.0.0.1:7000/"),
        );
        let y = homeserver_yaml_for(&opts);
        assert!(y.contains("enable_registration: true\n"));
        assert!(y.contains("registration_requires_token: true\n"));
        assert!(y.contains(
            "user_consent:\n  template_dir: /data/consent\n  version: \"1.0\"\n  policy_name: \"Terms of Service\"\n  require_at_registration: true\n"
        ));
        assert!(y.contains("\nform_secret: \""));
        assert!(y.contains("names: [client, federation, consent]\n"));
        assert!(y.contains("\npublic_baseurl: \"http://127.0.0.1:7000/\"\n"));
        let names: Vec<_> = files(&opts).into_iter().map(|f| f.0).collect();
        assert_eq!(
            names,
            [
                "homeserver.yaml",
                "signing.key",
                "consent/en/1.0.html",
                "consent/en/success.html"
            ]
        );
        assert!(CONSENT_TEMPLATE.contains("{{ version }}"));
    }

    #[test]
    fn email_sign_up_sends_plain_smtp_to_the_given_host() {
        let y = homeserver_yaml_for(&sign_up(
            SignUp {
                email: Some(Smtp {
                    host: "run-mailpit".into(),
                    port: 1025,
                }),
                ..Default::default()
            },
            Some("http://127.0.0.1:7000/"),
        ));
        assert!(y.contains("registrations_require_3pid:\n  - email\n"));
        assert!(y.contains("  smtp_host: \"run-mailpit\"\n  smtp_port: 1025\n"));
        assert!(y.contains("  enable_tls: false\n"));
        assert!(y.contains("  require_transport_security: false\n"));
        assert!(y.contains("notif_from: \"gacast testbed <noreply@synapse.test>\""));
        assert!(!y.contains("user_consent"));
        assert!(!y.contains("consent]"));
    }

    #[test]
    fn mas_mode_ignores_sign_up() {
        let y = homeserver_yaml_for(&Options {
            shared_secret: "s".into(),
            mode: Mode::Mas {
                public_base: "http://127.0.0.1:2/".into(),
                endpoint: "http://mas:8080/".into(),
                secret: "m".into(),
            },
            sign_up: SignUp {
                token: true,
                terms: true,
                ..Default::default()
            },
            ..Default::default()
        });
        assert!(!y.contains("registration_requires_token"));
        assert!(!y.contains("user_consent"));
        assert!(!y.contains("consent]"));
    }

    #[test]
    fn signing_key_format() {
        let k = signing_key();
        let parts: Vec<_> = k.split_whitespace().collect();
        assert_eq!(parts[0], "ed25519");
        assert!(parts[1].starts_with("a_"));
        assert_eq!(STANDARD_NO_PAD.decode(parts[2]).unwrap().len(), 32);
    }

    #[test]
    fn tar_has_both_files() {
        let t = config_tar("x").unwrap();
        let mut a = tar::Archive::new(&t[..]);
        let names: Vec<String> = a
            .entries()
            .unwrap()
            .map(|e| e.unwrap().path().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["homeserver.yaml", "signing.key"]);
    }
}
