//! URL previews through the authenticated media `preview_url` endpoint.

use gacast_core::{Event, LinkPreview, RoomId};
use matrix_sdk::ruma::{
    OwnedMxcUri, api::client::authenticated_media::get_media_preview::v1 as get_preview,
    events::room::MediaSource,
};
use serde_json::Value;

use crate::{
    chat::{decode_scaled, media_bytes},
    error::{Error, Result},
    service::{Inner, active_client},
};

/// The longest side of a preview picture, in pixels. The card draws it smaller.
const PREVIEW_SIDE: u32 = 480;

/// Asks the homeserver for a preview of `url` and fetches its picture. Core only sends this
/// for unencrypted rooms; the adapter checks the room again before the link leaves the device.
pub(crate) async fn load_preview(inner: &Inner, room: RoomId, url: String) {
    let result = fetch(inner, &room, &url).await.map_err(|e| {
        tracing::info!("url preview failed: {e}");
        e.user_message()
    });
    inner.sink.send(Event::PreviewLoaded { url, result });
}

async fn fetch(inner: &Inner, room: &RoomId, url: &str) -> Result<LinkPreview> {
    let client = active_client(inner).await?;
    let rid = matrix_sdk::ruma::RoomId::parse(room.as_str()).map_err(Error::external)?;
    let sdk_room = client
        .get_room(&rid)
        .ok_or_else(|| Error::other("err.unknown_room"))?;
    // An unknown state counts as encrypted: the server must not learn the link.
    let state = sdk_room.latest_encryption_state().await?;
    if state.is_encrypted() || state.is_unknown() {
        return Err(Error::other("preview.encrypted"));
    }
    let response = client
        .send(get_preview::Request::new(url.to_owned()))
        .await?;
    let og: Value = match response.data {
        Some(raw) => serde_json::from_str(raw.get())?,
        None => Value::Null,
    };
    let (title, description, image) = parse(&og);
    let image = match image {
        Some(mxc) => picture(inner, mxc).await,
        None => None,
    };
    Ok(LinkPreview {
        title,
        description,
        image,
    })
}

static PREVIEW_LOADS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);

/// A failed picture leaves the card without one; the words still show.
async fn picture(inner: &Inner, mxc: OwnedMxcUri) -> Option<gacast_core::Thumbnail> {
    let _turn = PREVIEW_LOADS.acquire().await.ok()?;
    let bytes = media_bytes(inner, MediaSource::Plain(mxc))
        .await
        .inspect_err(|e| tracing::info!("preview picture failed: {e}"))
        .ok()?;
    tokio::task::spawn_blocking(move || decode_scaled(&bytes, PREVIEW_SIDE))
        .await
        .ok()?
        .ok()
}

/// Title, description and picture of the OpenGraph data. Blank text counts as none.
pub fn parse(og: &Value) -> (Option<String>, Option<String>, Option<OwnedMxcUri>) {
    let text = |key: &str| {
        og.get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_owned)
    };
    let image = text("og:image")
        .filter(|i| i.starts_with("mxc://"))
        .map(OwnedMxcUri::from);
    (text("og:title"), text("og:description"), image)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opengraph_keys_become_the_card() {
        let og = serde_json::json!({
            "og:title": " Page ",
            "og:description": "",
            "og:image": "mxc://h/abc",
            "matrix:image:size": 10,
        });
        let (t, d, i) = parse(&og);
        assert_eq!(t.as_deref(), Some("Page"));
        assert_eq!(d, None);
        assert_eq!(i.unwrap().as_str(), "mxc://h/abc");
        assert_eq!(parse(&Value::Null), (None, None, None));
        let http = serde_json::json!({ "og:image": "https://x/y.png" });
        assert_eq!(parse(&http).2, None);
    }
}
