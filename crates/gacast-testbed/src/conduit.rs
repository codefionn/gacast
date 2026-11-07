//! Conduit stack: generated `conduit.toml`, image pull, container start, and
//! the TLS proxy that gives Conduit a federation port in the federation stack.
//!
//! Conduit serves client and federation requests on one plain HTTP port. In
//! the federation stack an nginx container terminates TLS on 8448 and
//! forwards to it, so the client port stays plain for the host tests.

use std::collections::HashMap;
use std::time::Duration;

use bollard::Docker;

use crate::Result;
use crate::container::{self, Image, Port, Spec};
use crate::pki::Leaf;

/// Exact release, so a moved tag cannot change a run.
pub const IMAGE: &str = "docker.io/matrixconduit/matrix-conduit";
pub const TAG: &str = "v0.10.15";
pub const SERVER_NAME: &str = "conduit.test";
pub const PORT: &str = "6167/tcp";
pub const PINNED: Image = Image {
    name: IMAGE,
    tag: TAG,
};
/// TLS terminator in front of Conduit's federation traffic.
pub const NGINX: Image = Image {
    name: "docker.io/library/nginx",
    tag: "1.28.0-alpine",
};
/// Container port of the TLS federation listener.
pub const FEDERATION_PORT: &str = "8448/tcp";
const READY_TIMEOUT: Duration = Duration::from_secs(90);
const DIR: &str = "gacast";

#[derive(Clone, Debug, Default)]
pub struct Options {
    /// Fixed host port, or `None` for a random one.
    pub host_port: Option<u16>,
    /// PEM of the test CA, when Conduit federates. Conduit reads its trust
    /// store from `SSL_CERT_FILE`, so this file replaces the built-in roots.
    pub ca_pem: Option<String>,
    /// `registration_token`: registration then asks for `m.login.registration_token` with
    /// this token instead of the dummy stage.
    pub registration_token: Option<String>,
    /// Registration through the client API is off (`allow_registration = false`).
    pub closed: bool,
}

/// `conduit.toml` of a throwaway server.
pub fn conduit_toml(opts: &Options) -> String {
    let federation = opts.ca_pem.is_some();
    // Clients that are given the loopback URL as a "server name" ask
    // `/.well-known/matrix/client` first. Conduit's default answer is
    // `https://conduit.test`, which only resolves inside the federation
    // network, so point it at the published port.
    let well_known = opts.host_port.map_or_else(String::new, |port| {
        format!("\n[global.well_known]\nclient = \"http://127.0.0.1:{port}\"\n")
    });
    // Keys of [global] must come before the well_known table.
    let open = !opts.closed;
    let token = opts
        .registration_token
        .as_ref()
        .map_or_else(String::new, |t| format!("registration_token = \"{t}\"\n"));
    format!(
        r#"[global]
server_name = "{SERVER_NAME}"
database_backend = "rocksdb"
database_path = "/var/lib/matrix-conduit"
address = "0.0.0.0"
port = 6167
max_request_size = 20_000_000
# Open registration with the dummy stage, as the app's register path expects, or with
# a registration token when one is set.
allow_registration = {open}
{token}allow_federation = {federation}
allow_encryption = true
allow_check_for_updates = false
# Without this Conduit asks matrix.org for signing keys first.
trusted_servers = []
{well_known}"#
    )
}

pub fn container_name(run_id: &str) -> String {
    format!("{run_id}-conduit")
}

pub fn proxy_name(run_id: &str) -> String {
    format!("{run_id}-conduit-tls")
}

pub struct Started {
    pub container: String,
    pub host_port: u16,
}

pub async fn launch(
    docker: &Docker,
    run_id: &str,
    network: &str,
    labels: HashMap<String, String>,
    opts: &Options,
) -> Result<Started> {
    let mut env = vec![format!("CONDUIT_CONFIG=/{DIR}/conduit.toml")];
    let mut files = vec![(format!("{DIR}/conduit.toml"), conduit_toml(opts))];
    if let Some(ca) = &opts.ca_pem {
        env.push(format!("SSL_CERT_FILE=/{DIR}/ca.pem"));
        files.push((format!("{DIR}/ca.pem"), ca.clone()));
    }
    let spec = Spec {
        name: container_name(run_id),
        image: PINNED,
        env,
        cmd: None,
        labels,
        network: network.to_string(),
        port: Some(Port {
            container: PORT,
            host: opts.host_port,
        }),
        files_dir: "/".to_string(),
        files,
        aliases: Vec::new(),
        extra_ports: Vec::new(),
        join_network_of: None,
    };
    let started = container::create_and_start(docker, spec).await?;
    Ok(Started {
        container: started.container,
        host_port: started.host_port.expect("port was requested"),
    })
}

/// `nginx.conf` for the TLS proxy.
pub fn proxy_conf(upstream: &str) -> String {
    format!(
        r#"error_log /dev/stderr info;
pid /tmp/nginx.pid;
events {{}}
http {{
  access_log /dev/stdout;
  server {{
    listen 8448 ssl;
    server_name {SERVER_NAME};
    ssl_certificate /etc/nginx/tls/cert.pem;
    ssl_certificate_key /etc/nginx/tls/key.pem;
    client_max_body_size 100m;
    location / {{
      proxy_pass http://{upstream}:6167;
      proxy_http_version 1.1;
      proxy_set_header Host $host;
      proxy_set_header X-Forwarded-For $remote_addr;
    }}
  }}
}}
"#
    )
}

/// Start the proxy that answers as `conduit.test` on the run's network.
pub async fn launch_proxy(
    docker: &Docker,
    run_id: &str,
    network: &str,
    labels: HashMap<String, String>,
    leaf: &Leaf,
) -> Result<String> {
    let spec = Spec {
        name: proxy_name(run_id),
        image: NGINX,
        env: Vec::new(),
        cmd: None,
        labels,
        network: network.to_string(),
        port: None,
        files_dir: "/etc/nginx".to_string(),
        files: vec![
            (
                "nginx.conf".to_string(),
                proxy_conf(&container_name(run_id)),
            ),
            ("tls/cert.pem".to_string(), leaf.cert_pem.clone()),
            ("tls/key.pem".to_string(), leaf.key_pem.clone()),
        ],
        aliases: vec![SERVER_NAME.to_string()],
        extra_ports: Vec::new(),
        join_network_of: None,
    };
    Ok(container::create_and_start(docker, spec).await?.container)
}

/// Poll `/_matrix/client/versions` until Conduit answers.
pub async fn wait_ready(
    docker: &Docker,
    http: &reqwest::Client,
    container: &str,
    base: &url::Url,
) -> Result<()> {
    let url = base.join("_matrix/client/versions")?;
    container::wait_http(docker, http, container, &url, "Conduit", READY_TIMEOUT).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toml_has_open_registration_and_no_federation_by_default() {
        let t = conduit_toml(&Options::default());
        assert!(t.contains("server_name = \"conduit.test\""));
        assert!(t.contains("allow_registration = true"));
        assert!(t.contains("allow_federation = false"));
        assert!(t.contains("allow_encryption = true"));
        assert!(t.contains("trusted_servers = []"));
    }

    #[test]
    fn well_known_points_at_the_published_port() {
        let t = conduit_toml(&Options {
            host_port: Some(4242),
            ..Default::default()
        });
        assert!(t.contains("[global.well_known]\nclient = \"http://127.0.0.1:4242\""));
        assert!(!conduit_toml(&Options::default()).contains("well_known"));
    }

    #[test]
    fn federation_turns_on_with_a_ca() {
        let t = conduit_toml(&Options {
            host_port: None,
            ca_pem: Some("ca".into()),
            ..Default::default()
        });
        assert!(t.contains("allow_federation = true"));
    }

    #[test]
    fn a_registration_token_lands_in_the_global_table() {
        assert!(!conduit_toml(&Options::default()).contains("registration_token"));
        let t = conduit_toml(&Options {
            host_port: Some(4242),
            registration_token: Some("t0ken".into()),
            ..Default::default()
        });
        let at = t.find("registration_token = \"t0ken\"\n").unwrap();
        assert!(at < t.find("[global.well_known]").unwrap());
        assert!(t.contains("allow_registration = true\n"));
    }

    #[test]
    fn proxy_forwards_to_conduit_with_tls_on() {
        let c = proxy_conf("run-conduit");
        assert!(c.contains("listen 8448 ssl;"));
        assert!(c.contains("proxy_pass http://run-conduit:6167;"));
    }
}
