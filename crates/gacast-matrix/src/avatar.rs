use gacast_core::Thumbnail;
use matrix_sdk::{
    Client,
    media::{MediaFormat, MediaRequestParameters, MediaThumbnailSettings},
    ruma::{OwnedMxcUri, api::client::media::get_content_thumbnail::v3::Method, uint},
};

use crate::error::{Error, Result};

const SIZE: u32 = 64;

/// Downloads the 64x64 thumbnail of `mxc` and decodes it to RGBA.
pub(crate) async fn fetch_thumbnail(client: &Client, mxc: &str) -> Result<Thumbnail> {
    let source = matrix_sdk::ruma::events::room::MediaSource::Plain(OwnedMxcUri::from(mxc));
    let settings = MediaThumbnailSettings::with_method(Method::Scale, uint!(64), uint!(64));
    let request = MediaRequestParameters {
        source,
        format: MediaFormat::Thumbnail(settings),
    };
    let bytes = client.media().get_media_content(&request, true).await?;
    tokio::task::spawn_blocking(move || decode(&bytes))
        .await
        .map_err(Error::external)?
}

/// At most this many pictures of people and rooms download at once. A room list of a few
/// hundred rooms asks for each row's picture as it shows.
static LOADS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(6);

/// Fetches the thumbnail of the picture `mxc` of a person or a room and answers
/// [`gacast_core::Command::LoadAvatar`] with [`gacast_core::Event::AvatarLoaded`].
pub(crate) async fn load(inner: &crate::service::Inner, mxc: String) {
    let result = async {
        let client = crate::service::active_client(inner).await?;
        let _turn = LOADS.acquire().await.map_err(Error::external)?;
        fetch_thumbnail(&client, &mxc).await
    }
    .await
    .map_err(|e| {
        tracing::debug!("avatar {mxc}: {e}");
        e.user_message()
    });
    inner
        .sink
        .send(gacast_core::Event::AvatarLoaded { mxc, result });
}

pub(crate) fn decode(bytes: &[u8]) -> Result<Thumbnail> {
    let img = image::load_from_memory(bytes).map_err(Error::external)?;
    let img = if img.width() > SIZE || img.height() > SIZE {
        img.thumbnail(SIZE, SIZE)
    } else {
        img
    };
    let rgba = img.to_rgba8();
    Ok(Thumbnail {
        width: rgba.width(),
        height: rgba.height(),
        rgba: rgba.into_raw(),
    })
}

#[cfg(test)]
mod tests {
    use super::decode;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(w, h, image::Rgba([10, 20, 30, 255]));
        let mut out = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        out
    }

    #[test]
    fn decodes_to_rgba() {
        let t = decode(&png(4, 2)).unwrap();
        assert_eq!((t.width, t.height), (4, 2));
        assert_eq!(&t.rgba[..4], &[10, 20, 30, 255]);
    }

    #[test]
    fn big_images_shrink_to_64() {
        let t = decode(&png(256, 128)).unwrap();
        assert_eq!((t.width, t.height), (64, 32));
        assert_eq!(t.rgba.len(), 64 * 32 * 4);
    }

    #[test]
    fn garbage_is_an_error() {
        assert!(decode(b"not an image").is_err());
    }
}
