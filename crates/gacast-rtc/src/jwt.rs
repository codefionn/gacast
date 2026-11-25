//! The MatrixRTC jwt service (lk-jwt-service): trades a Matrix OpenID token for a LiveKit
//! URL and access token. It has two endpoints. `/sfu/get` is the one every version has: its
//! token names us `{mxid}:{device_id}`, which is how clients find the one who publishes.
//! `/get_token` came with the services that let every member publish on the SFU of their own
//! homeserver: its token names us by a hash, and is for listening on someone else's SFU.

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

/// Maximum JWT service response size we will buffer in memory.
const MAX_JWT_BODY: usize = 64 * 1024;

async fn read_body(mut resp: reqwest::Response, status: u16) -> Result<String> {
    let mut bytes = Vec::new();
    while let Some(chunk) = resp.chunk().await? {
        if bytes.len().saturating_add(chunk.len()) > MAX_JWT_BODY {
            return Err(Error::Jwt {
                status,
                body: "jwt service response too large".to_owned(),
            });
        }
        bytes.extend_from_slice(&chunk);
    }
    String::from_utf8(bytes).map_err(|e| Error::Jwt {
        status,
        body: format!("jwt service response is not UTF-8: {e}"),
    })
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
    let body = read_body(resp, status.as_u16()).await?;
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

/// The slot of a room's one call, as the service hashes it into the name of the LiveKit room.
const SLOT_ID: &str = "m.call#ROOM";

/// A token to listen with on the SFU of `service_url`, where another member of the call
/// publishes: `{room_id, slot_id, openid_token, member}` posted to `<service_url>/get_token`.
/// A service from before that endpoint is asked at `/sfu/get`, like [`get_jwt`].
pub async fn get_listener_jwt(
    http: &reqwest::Client,
    service_url: &str,
    openid: &OpenIdToken,
    room: &str,
    user: &str,
    device_id: &str,
    member_id: &str,
) -> Result<SfuGrant> {
    let url = format!("{}/get_token", service_url.trim_end_matches('/'));
    let resp = http
        .post(url)
        .json(&listener_body(openid, room, user, device_id, member_id))
        .send()
        .await?;
    let status = resp.status();
    if matches!(status.as_u16(), 404 | 405) {
        return get_jwt(http, service_url, openid, room, device_id).await;
    }
    let body = read_body(resp, status.as_u16()).await?;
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

fn listener_body(
    openid: &OpenIdToken,
    room: &str,
    user: &str,
    device_id: &str,
    member_id: &str,
) -> serde_json::Value {
    serde_json::json!({
        "room_id": room,
        "slot_id": SLOT_ID,
        "openid_token": openid,
        "member": {
            "id": member_id,
            "claimed_user_id": user,
            "claimed_device_id": device_id,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_listener_request_names_the_room_the_slot_and_the_member() {
        let openid = OpenIdToken {
            access_token: "t".into(),
            token_type: "Bearer".into(),
            matrix_server_name: "x.test".into(),
            expires_in: 3600,
        };
        let body = listener_body(&openid, "!r:x.test", "@a:x.test", "DEV", "@a:x.test:DEV");
        assert_eq!(body["room_id"], "!r:x.test");
        assert_eq!(body["slot_id"], "m.call#ROOM");
        assert_eq!(body["openid_token"]["matrix_server_name"], "x.test");
        assert_eq!(body["member"]["id"], "@a:x.test:DEV");
        assert_eq!(body["member"]["claimed_user_id"], "@a:x.test");
        assert_eq!(body["member"]["claimed_device_id"], "DEV");
    }
}
