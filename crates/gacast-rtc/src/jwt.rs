//! The MatrixRTC jwt service (lk-jwt-service): trades a Matrix OpenID token for a LiveKit
//! URL and access token.

use serde::{Deserialize, Serialize};

use crate::{Error, Result};

/// What the homeserver's `openid/request_token` returns, and what `/sfu/get` takes.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OpenIdToken {
    pub access_token: String,
    pub token_type: String,
    pub matrix_server_name: String,
    pub expires_in: u64,
}

/// Where to connect and the token to connect with.
#[derive(Clone, Debug, Deserialize)]
pub struct SfuGrant {
    pub url: String,
    pub jwt: String,
}

/// Posts `{room, openid_token, device_id}` to `<service_url>/sfu/get`. The LiveKit identity
/// in the token is `{mxid}:{device_id}`.
pub async fn get_jwt(
    http: &reqwest::Client,
    service_url: &str,
    openid: &OpenIdToken,
    room: &str,
    device_id: &str,
) -> Result<SfuGrant> {
    let url = format!("{}/sfu/get", service_url.trim_end_matches('/'));
    let resp = http
        .post(url)
        .json(&serde_json::json!({
            "room": room,
            "openid_token": openid,
            "device_id": device_id,
        }))
        .send()
        .await?;
    let status = resp.status();
    let body = resp.text().await?;
    if !status.is_success() {
        return Err(Error::Jwt {
            status: status.as_u16(),
            body,
        });
    }
    serde_json::from_str(&body).map_err(|e| Error::Jwt {
        status: status.as_u16(),
        body: format!("{body:?}: {e}"),
    })
}
