//! The global display name and avatar of the signed-in user.
//!
//! A picked picture is cropped to its centre square, scaled down to [`SIDE`] pixels and
//! re-encoded before it leaves the device, so the upload stays under [`MAX_BYTES`] whatever the
//! user picked. Every change ends in the matching `AccountNamed` or `AccountAvatar` once the
//! server took it.

use std::path::Path;

use gacast_core::{AccountId, Event, MediaRef, Message};
use image::{DynamicImage, ImageFormat, imageops::FilterType};
use matrix_sdk::Client;

use crate::EventSink;
use crate::error::{Error, Result};

/// The side of the square avatar that is uploaded, in pixels.
pub(crate) const SIDE: u32 = 512;
/// The largest avatar upload, in bytes.
pub(crate) const MAX_BYTES: usize = 1024 * 1024;
/// The largest picture file that is read at all.
const MAX_FILE: u64 = 50 * 1024 * 1024;

/// Sets the display name and tells core once the server took it.
pub(crate) async fn set_display_name(
    client: &Client,
    sink: &dyn EventSink,
    account: AccountId,
    name: &str,
) -> Result<()> {
    client.account().set_display_name(Some(name)).await?;
    sink.send(Event::AccountNamed {
        account,
        name: name.to_owned(),
    });
    Ok(())
}

/// Reads, squares and uploads the picture at `path`, sets it as the avatar and sends its
/// thumbnail to core.
pub(crate) async fn set_avatar(
    client: &Client,
    sink: &dyn EventSink,
    account: AccountId,
    path: std::path::PathBuf,
) -> Result<()> {
    // Decoding and encoding take a while for a large photo: off the runtime's threads.
    let (bytes, mime, thumbnail) = tokio::task::spawn_blocking(move || {
        let (bytes, mime) = prepare(&path)?;
        let thumbnail = crate::avatar::decode(&bytes).ok();
        Ok::<_, Error>((bytes, mime, thumbnail))
    })
    .await
    .map_err(Error::external)??;
    let mxc = client.account().upload_avatar(&mime, bytes).await?;
    sink.send(Event::AccountAvatar {
        account,
        avatar: Some(MediaRef {
            mxc: mxc.to_string(),
            thumbnail,
        }),
    });
    Ok(())
}

/// Clears the avatar and tells core.
pub(crate) async fn remove_avatar(
    client: &Client,
    sink: &dyn EventSink,
    account: AccountId,
) -> Result<()> {
    client.account().set_avatar_url(None).await?;
    sink.send(Event::AccountAvatar {
        account,
        avatar: None,
    });
    Ok(())
}

/// The avatar the server has for the signed-in user, with its thumbnail. `Ok(None)` when it
/// has none; an error when the server could not be asked.
pub(crate) async fn fetch_own_avatar(
    client: &Client,
) -> std::result::Result<Option<MediaRef>, matrix_sdk::Error> {
    let Some(mxc) = client.account().get_avatar_url().await? else {
        return Ok(None);
    };
    let thumbnail = crate::avatar::fetch_thumbnail(client, mxc.as_str())
        .await
        .ok();
    Ok(Some(MediaRef {
        mxc: mxc.to_string(),
        thumbnail,
    }))
}

/// The picture at `path` as a square PNG, or a JPEG when the PNG is over [`MAX_BYTES`]. A
/// photo is turned upright by its EXIF orientation first, so the square is cut from the
/// picture the user sees.
pub(crate) fn prepare(path: &Path) -> Result<(Vec<u8>, mime::Mime)> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_owned();
    let unreadable = |e: &dyn std::fmt::Display| {
        Error::other(
            Message::new("err.avatar_read")
                .with("name", name.clone())
                .with("error", e.to_string()),
        )
    };
    let meta = std::fs::metadata(path).map_err(|e| unreadable(&e))?;
    if meta.len() > MAX_FILE {
        return Err(Error::other(
            Message::new("err.avatar_too_large").with("name", name),
        ));
    }
    let bytes = std::fs::read(path).map_err(|e| unreadable(&e))?;
    let img = upright(&bytes).map_err(|_| {
        Error::other(Message::new("err.avatar_not_image").with("name", name.clone()))
    })?;
    encode(&square(&img))
}

/// Decodes `bytes` and turns the picture the way its EXIF orientation says. Cameras store a
/// portrait photo sideways and mark how to turn it.
fn upright(bytes: &[u8]) -> image::ImageResult<DynamicImage> {
    use image::ImageDecoder as _;
    let mut decoder = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()?
        .into_decoder()?;
    let orientation = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(decoder)?;
    img.apply_orientation(orientation);
    Ok(img)
}

/// The centre square of `img`, at most [`SIDE`] pixels wide.
fn square(img: &DynamicImage) -> DynamicImage {
    let side = img.width().min(img.height());
    let x = (img.width() - side) / 2;
    let y = (img.height() - side) / 2;
    let cropped = img.crop_imm(x, y, side, side);
    if side > SIDE {
        cropped.resize_exact(SIDE, SIDE, FilterType::Lanczos3)
    } else {
        cropped
    }
}

fn encode(img: &DynamicImage) -> Result<(Vec<u8>, mime::Mime)> {
    let png = write(img, ImageFormat::Png)?;
    if png.len() <= MAX_BYTES {
        return Ok((png, mime::IMAGE_PNG));
    }
    // JPEG has no alpha; a photo that large has none worth keeping.
    let mut rgb = DynamicImage::ImageRgb8(img.to_rgb8());
    loop {
        let jpeg = write(&rgb, ImageFormat::Jpeg)?;
        if jpeg.len() <= MAX_BYTES || rgb.width() <= 64 {
            return Ok((jpeg, mime::IMAGE_JPEG));
        }
        let side = rgb.width() / 2;
        rgb = rgb.resize_exact(side, side, FilterType::Triangle);
    }
}

fn write(img: &DynamicImage, format: ImageFormat) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), format)
        .map_err(Error::external)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(dir: &Path, img: &DynamicImage, name: &str) -> std::path::PathBuf {
        let path = dir.join(name);
        img.save(&path).unwrap();
        path
    }

    #[test]
    fn a_wide_picture_becomes_a_capped_square_png() {
        let dir = tempfile::tempdir().unwrap();
        let img = DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            1200,
            700,
            image::Rgba([200, 10, 10, 255]),
        ));
        let (bytes, mime) = prepare(&file(dir.path(), &img, "wide.png")).unwrap();
        assert_eq!(mime, mime::IMAGE_PNG);
        let back = image::load_from_memory(&bytes).unwrap();
        assert_eq!((back.width(), back.height()), (SIDE, SIDE));
    }

    #[test]
    fn noise_that_is_too_big_as_png_goes_out_as_jpeg_under_the_cap() {
        let dir = tempfile::tempdir().unwrap();
        let mut seed = 7u32;
        // Noise in all four channels does not compress: 512 x 512 x 4 bytes is over the cap.
        let img = image::RgbaImage::from_fn(900, 900, |_, _| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            image::Rgba(seed.to_le_bytes())
        });
        let path = file(dir.path(), &DynamicImage::ImageRgba8(img), "noise.png");
        let (bytes, mime) = prepare(&path).unwrap();
        assert_eq!(mime, mime::IMAGE_JPEG);
        assert!(bytes.len() <= MAX_BYTES);
    }

    #[test]
    fn a_sideways_photo_is_turned_upright_before_the_square_is_cut() {
        use image::ImageEncoder as _;
        // 200 x 100, red on the left, blue on the right. EXIF orientation 6 says: turn a
        // quarter clockwise to view. Upright it is 100 x 200, red on top, blue below.
        let img = image::RgbImage::from_fn(200, 100, |x, _| {
            if x < 100 {
                image::Rgb([255, 0, 0])
            } else {
                image::Rgb([0, 0, 255])
            }
        });
        // A little-endian TIFF header with one IFD entry: Orientation (0x0112) = 6.
        let exif = vec![
            0x49, 0x49, 0x2A, 0x00, 0x08, 0x00, 0x00, 0x00, 0x01, 0x00, 0x12, 0x01, 0x03, 0x00,
            0x01, 0x00, 0x00, 0x00, 0x06, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        ];
        let mut jpeg = Vec::new();
        let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 95);
        encoder.set_exif_metadata(exif).unwrap();
        encoder
            .write_image(img.as_raw(), 200, 100, image::ExtendedColorType::Rgb8)
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("portrait.jpg");
        std::fs::write(&path, jpeg).unwrap();
        let (bytes, _) = prepare(&path).unwrap();
        let back = image::load_from_memory(&bytes).unwrap().to_rgb8();
        assert_eq!(back.dimensions(), (100, 100));
        // The middle square of the upright picture: red above, blue below.
        let top = back.get_pixel(50, 10);
        let bottom = back.get_pixel(50, 90);
        assert!(top[0] > 200 && top[2] < 60, "top is {top:?}");
        assert!(bottom[2] > 200 && bottom[0] < 60, "bottom is {bottom:?}");
    }

    #[test]
    fn a_file_that_is_no_picture_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("notes.txt");
        std::fs::write(&path, "hello").unwrap();
        let e = prepare(&path).unwrap_err();
        assert!(matches!(e, Error::Other(m) if m.id() == "err.avatar_not_image"));
    }
}
