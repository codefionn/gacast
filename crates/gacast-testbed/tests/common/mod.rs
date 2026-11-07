#![allow(dead_code)]

use bollard::Docker;
use gacast_testbed::Engine;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use url::Url;

pub async fn docker() -> Docker {
    Engine::discover()
        .await
        .expect("a container engine is required")
        .connect()
        .expect("connect to engine")
}

pub fn http() -> reqwest::Client {
    reqwest::Client::builder().no_proxy().build().unwrap()
}

/// A one-request listener on 127.0.0.1, standing in for the app's loopback
/// redirect server. `request` resolves to the URL the browser requested.
pub struct Loopback {
    pub base: Url,
    pub request: JoinHandle<Url>,
}

impl Loopback {
    pub async fn bind() -> Loopback {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let base = Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap();
        let b = base.clone();
        let request = tokio::spawn(async move {
            let (mut s, _) = l.accept().await.unwrap();
            let mut buf = vec![0u8; 8192];
            let n = s.read(&mut buf).await.unwrap();
            let head = String::from_utf8_lossy(&buf[..n]).into_owned();
            let target = head.split_whitespace().nth(1).unwrap_or("/").to_string();
            let body = "You can close this tab.";
            let _ = s
                .write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: text/plain\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .as_bytes(),
                )
                .await;
            b.join(&target).unwrap()
        });
        Loopback { base, request }
    }

    pub fn redirect_uri(&self) -> Url {
        self.base.join("callback").unwrap()
    }

    pub async fn received(self) -> Url {
        tokio::time::timeout(std::time::Duration::from_secs(10), self.request)
            .await
            .expect("the browser did not reach the loopback listener")
            .unwrap()
    }
}

// ---- OAuth helpers for the MAS stack ----

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub struct Registered {
    pub client_id: String,
}

/// Dynamic client registration with MAS, as gacast does it: a native client
/// with loopback redirect URIs and no secret.
pub async fn register_client(meta: &Value, redirect_uri: &Url) -> Registered {
    let resp = http()
        .post(meta["registration_endpoint"].as_str().unwrap())
        .json(&json!({
            "client_name": "gacast testbed",
            "client_uri": "https://example.org/gacast",
            "application_type": "native",
            "redirect_uris": [redirect_uri.as_str()],
            "grant_types": [
                "authorization_code",
                "refresh_token",
                "urn:ietf:params:oauth:grant-type:device_code"
            ],
            "response_types": ["code"],
            "token_endpoint_auth_method": "none",
        }))
        .send()
        .await
        .unwrap();
    let status = resp.status();
    let body: Value = resp.json().await.unwrap();
    assert!(status.is_success(), "client registration: {status} {body}");
    Registered {
        client_id: body["client_id"].as_str().unwrap().to_string(),
    }
}

pub struct Pkce {
    pub verifier: String,
    pub challenge: String,
}

pub fn pkce() -> Pkce {
    let verifier = gacast_testbed::synapse::random_token(64);
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    Pkce {
        verifier,
        challenge,
    }
}

pub fn authorize_url(
    meta: &Value,
    client_id: &str,
    redirect_uri: &Url,
    pkce: &Pkce,
    create: bool,
) -> Url {
    let mut u = Url::parse(meta["authorization_endpoint"].as_str().unwrap()).unwrap();
    {
        let mut q = u.query_pairs_mut();
        q.append_pair("response_type", "code")
            .append_pair("client_id", client_id)
            .append_pair("redirect_uri", redirect_uri.as_str())
            .append_pair(
                "scope",
                "openid urn:matrix:client:api:* urn:matrix:client:device:gacasttestdev",
            )
            .append_pair("state", "st4te")
            .append_pair("code_challenge", &pkce.challenge)
            .append_pair("code_challenge_method", "S256")
            .append_pair("response_mode", "query");
        if create {
            q.append_pair("prompt", "create");
        }
    }
    u
}

pub async fn exchange_code(
    meta: &Value,
    client_id: &str,
    redirect_uri: &Url,
    callback: &Url,
    pkce: &Pkce,
) -> Value {
    let pairs: std::collections::HashMap<_, _> = callback.query_pairs().into_owned().collect();
    assert_eq!(
        pairs.get("state").map(String::as_str),
        Some("st4te"),
        "{callback}"
    );
    let code = pairs
        .get("code")
        .unwrap_or_else(|| panic!("no code in {callback}"));
    let resp = http()
        .post(meta["token_endpoint"].as_str().unwrap())
        .form(&[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", redirect_uri.as_str()),
            ("client_id", client_id),
            ("code_verifier", &pkce.verifier),
        ])
        .send()
        .await
        .unwrap();
    let status = resp.status();
    let body: Value = resp.json().await.unwrap();
    assert!(status.is_success(), "token exchange: {status} {body}");
    body
}

pub async fn whoami(homeserver: &Url, token: &str) -> reqwest::Response {
    http()
        .get(homeserver.join("_matrix/client/v3/account/whoami").unwrap())
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
}

pub async fn auth_metadata(homeserver: &Url) -> Value {
    http()
        .get(homeserver.join("_matrix/client/v1/auth_metadata").unwrap())
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap()
}
