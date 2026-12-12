//! LiveKit and lk-jwt-service for the voice call tests.
//!
//! ## Networking (what worked)
//!
//! The URL the jwt service returns must work in two places: in the jwt container, which calls
//! LiveKit itself, and on the host, where the tests connect.
//!
//! 1. Publishing LiveKit on 127.0.0.1 and reaching it from the jwt container through
//!    `host.containers.internal` does not work on rootless Podman with pasta: that name maps
//!    to the host's address, not to its loopback, so the connection is refused.
//! 2. Host networking would need the jwt container to find `synapse.test` and `conduit.test`
//!    by name. Only the run network resolves those names, and the host does not.
//! 3. What works: LiveKit listens on the very ports it publishes (the host and container port
//!    numbers are equal, so the ICE candidate `node_ip:port` is right for the host), and the
//!    jwt container joins the network namespace of the LiveKit container. Inside it,
//!    `ws://127.0.0.1:<port>` is LiveKit, and DNS still answers for the run network, so the jwt
//!    service reaches `synapse.test:8448` or `conduit.test:8448`. The host connects to the same
//!    URL. All published ports belong to the LiveKit container.
//!
//! ## Trust
//!
//! The jwt service checks the OpenID token at `https://<server name>:8448`. It trusts the
//! run's test CA through `SSL_CERT_FILE`, which replaces its root list. No certificate
//! check is switched off.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use bollard::Docker;
use serde::Deserialize;
use url::Url;

use crate::container::{self, Image, Spec};
use crate::{Error, Result};

/// Exact release, so a moved tag cannot change a run.
pub const LIVEKIT: Image = Image {
    name: "docker.io/livekit/livekit-server",
    tag: "v1.13.11",
};
pub const JWT: Image = Image {
    name: "ghcr.io/element-hq/lk-jwt-service",
    tag: "0.9.0",
};
/// The API key LiveKit and the jwt service share in a run.
pub const API_KEY: &str = "gacast";
const READY_TIMEOUT: Duration = Duration::from_secs(60);
const DIR: &str = "gacast";

/// Host ports of the LiveKit container, each also its container port.
#[derive(Clone, Copy, Debug)]
pub struct Ports {
    /// LiveKit signalling (websocket and the HTTP API), TCP.
    pub signal: u16,
    /// ICE over TCP, the fallback when UDP is blocked.
    pub tcp: u16,
    /// ICE over UDP, one port for all media.
    pub udp: u16,
    /// The jwt service, TCP.
    pub jwt: u16,
}

/// Host-side view of a started LiveKit and jwt service.
#[derive(Clone, Debug)]
pub struct Rtc {
    /// `ws://127.0.0.1:<port>/`, the URL the jwt service hands out. It works on the host and
    /// in the jwt container.
    pub livekit_url: Url,
    /// `http://127.0.0.1:<port>/`, where `POST sfu/get` goes.
    pub jwt_url: Url,
    pub api_key: String,
    pub api_secret: String,
}

pub fn livekit_name(run_id: &str) -> String {
    format!("{run_id}-livekit")
}

pub fn jwt_name(run_id: &str) -> String {
    format!("{run_id}-lk-jwt")
}

/// The LiveKit server config.
pub fn livekit_yaml(ports: &Ports, secret: &str) -> String {
    format!(
        r#"port: {signal}
rtc:
  tcp_port: {tcp}
  udp_port: {udp}
  use_external_ip: false
  node_ip: 127.0.0.1
keys:
  {API_KEY}: {secret}
"#,
        signal = ports.signal,
        tcp = ports.tcp,
        udp = ports.udp,
    )
}

/// Environment of the jwt service. `server_names` is the comma-separated list of
/// server names it gives full access to.
pub fn jwt_env(ports: &Ports, secret: &str, server_names: &str) -> Vec<String> {
    vec![
        format!("LIVEKIT_URL=ws://127.0.0.1:{}", ports.signal),
        format!("LIVEKIT_KEY={API_KEY}"),
        format!("LIVEKIT_SECRET={secret}"),
        format!("LIVEKIT_FULL_ACCESS_HOMESERVERS={server_names}"),
        format!("LIVEKIT_JWT_BIND=:{}", ports.jwt),
        // Go reads the trust list from here, instead of its system roots.
        format!("SSL_CERT_FILE=/{DIR}/ca.pem"),
    ]
}

/// Starts LiveKit and the jwt service on the run network. `ca_pem` is the run's test CA, and
/// `server_names` the comma-separated homeserver names the jwt service accepts tokens from.
/// The containers are named after `name`: the run id, or something longer for a second pair.
#[allow(clippy::too_many_arguments)]
pub async fn launch(
    docker: &Docker,
    http: &reqwest::Client,
    run_id: &str,
    name: &str,
    labels: &HashMap<String, String>,
    ports: Ports,
    ca_pem: &str,
    server_names: &str,
) -> Result<Rtc> {
    let secret = crate::synapse::random_token(48);
    let livekit = livekit_name(name);
    let spec = Spec {
        name: livekit.clone(),
        image: LIVEKIT,
        env: vec![format!("LIVEKIT_CONFIG={}", livekit_yaml(&ports, &secret))],
        cmd: None,
        labels: labels.clone(),
        network: run_id.to_string(),
        port: None,
        files_dir: "/".to_string(),
        files: Vec::new(),
        aliases: Vec::new(),
        extra_ports: vec![
            (format!("{}/tcp", ports.signal), ports.signal),
            (format!("{}/tcp", ports.tcp), ports.tcp),
            (format!("{}/udp", ports.udp), ports.udp),
            (format!("{}/tcp", ports.jwt), ports.jwt),
        ],
        join_network_of: None,
    };
    container::create_and_start(docker, spec).await?;

    let jwt = jwt_name(name);
    let spec = Spec {
        name: jwt.clone(),
        image: JWT,
        env: jwt_env(&ports, &secret, server_names),
        cmd: None,
        labels: labels.clone(),
        network: run_id.to_string(),
        port: None,
        files_dir: "/".to_string(),
        files: vec![(format!("{DIR}/ca.pem"), ca_pem.to_string())],
        aliases: Vec::new(),
        extra_ports: Vec::new(),
        join_network_of: Some(livekit.clone()),
    };
    container::create_and_start(docker, spec).await?;

    let rtc = Rtc {
        livekit_url: Url::parse(&format!("ws://127.0.0.1:{}/", ports.signal))?,
        jwt_url: Url::parse(&format!("http://127.0.0.1:{}/", ports.jwt))?,
        api_key: API_KEY.to_string(),
        api_secret: secret,
    };
    let signal = Url::parse(&format!("http://127.0.0.1:{}/", ports.signal))?;
    container::wait_http(docker, http, &livekit, &signal, "LiveKit", READY_TIMEOUT).await?;
    wait_answering(docker, http, &jwt, &rtc.jwt_url.join("healthz")?).await?;
    Ok(rtc)
}

/// Polls `url` until the server answers with any status. The jwt service has no body worth
/// reading, so a refused connection is the only "not yet".
async fn wait_answering(
    docker: &Docker,
    http: &reqwest::Client,
    container: &str,
    url: &Url,
) -> Result<()> {
    let deadline = Instant::now() + READY_TIMEOUT;
    loop {
        if http.get(url.clone()).send().await.is_ok() {
            return Ok(());
        }
        if Instant::now() >= deadline {
            let logs = container::tail_logs(docker, container).await;
            return Err(Error::Timeout(format!(
                "the jwt service did not answer {url}. Log tail:\n{logs}"
            )));
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
}

/// What `user/<id>/openid/request_token` returns, and what `/sfu/get` takes as `openid_token`.
#[derive(Clone, Debug, Deserialize, serde::Serialize)]
pub struct OpenIdToken {
    pub access_token: String,
    pub token_type: String,
    pub matrix_server_name: String,
    pub expires_in: u64,
}

/// What `/sfu/get` returns: where to connect and the token to connect with.
#[derive(Clone, Debug, Deserialize)]
pub struct SfuGrant {
    pub url: String,
    pub jwt: String,
}

/// Asks the jwt service at `jwt_url` for access to the LiveKit room of `room`.
pub async fn sfu_get(
    http: &reqwest::Client,
    jwt_url: &Url,
    room: &str,
    token: &OpenIdToken,
    device_id: &str,
) -> Result<SfuGrant> {
    let resp = http
        .post(jwt_url.join("sfu/get")?)
        .json(&serde_json::json!({
            "room": room,
            "openid_token": token,
            "device_id": device_id,
        }))
        .send()
        .await?;
    let status = resp.status();
    let body = resp.text().await?;
    if !status.is_success() {
        return Err(Error::Other(format!("sfu/get answered {status}: {body}")));
    }
    serde_json::from_str(&body).map_err(|e| Error::Other(format!("sfu/get body {body:?}: {e}")))
}

/// Asks LiveKit at `url` (as `sfu/get` returned it, `ws://` or `wss://`) whether it
/// accepts `jwt` for a connection. LiveKit answers `/rtc/validate` with 200 and `success`.
pub async fn validate(http: &reqwest::Client, url: &str, jwt: &str) -> Result<()> {
    let base = url
        .replacen("wss://", "https://", 1)
        .replacen("ws://", "http://", 1);
    let mut target = Url::parse(&base)?.join("rtc/validate")?;
    target.query_pairs_mut().append_pair("access_token", jwt);
    let resp = http.get(target).send().await?;
    let status = resp.status();
    let body = resp.text().await?;
    if status.is_success() {
        Ok(())
    } else {
        Err(Error::Other(format!(
            "LiveKit rejected the token: {status} {body}"
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PORTS: Ports = Ports {
        signal: 7001,
        tcp: 7002,
        udp: 7003,
        jwt: 7004,
    };

    #[test]
    fn livekit_advertises_the_loopback_on_the_ports_it_publishes() {
        let y = livekit_yaml(&PORTS, "s3cret");
        assert!(y.contains("port: 7001\n"));
        assert!(y.contains("tcp_port: 7002"));
        assert!(y.contains("udp_port: 7003"));
        assert!(y.contains("node_ip: 127.0.0.1"));
        assert!(y.contains("use_external_ip: false"));
        assert!(y.contains("gacast: s3cret"));
    }

    #[test]
    fn the_jwt_service_reaches_livekit_on_its_own_loopback_and_trusts_the_run_ca() {
        let env = jwt_env(&PORTS, "s3cret", "synapse.test");
        assert!(env.contains(&"LIVEKIT_URL=ws://127.0.0.1:7001".to_string()));
        assert!(env.contains(&"LIVEKIT_FULL_ACCESS_HOMESERVERS=synapse.test".to_string()));
        assert!(env.contains(&"LIVEKIT_JWT_BIND=:7004".to_string()));
        assert!(env.contains(&"SSL_CERT_FILE=/gacast/ca.pem".to_string()));
        assert!(!env.iter().any(|e| e.contains("INSECURE_SKIP_VERIFY")));
    }

    #[test]
    fn the_jwt_service_takes_a_comma_separated_list_of_server_names() {
        let env = jwt_env(&PORTS, "s3cret", "synapse.test,conduit.test");
        assert!(
            env.contains(&"LIVEKIT_FULL_ACCESS_HOMESERVERS=synapse.test,conduit.test".to_string())
        );
    }
}
