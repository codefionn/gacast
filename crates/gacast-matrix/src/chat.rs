//! What the user does to a message or with a file in the open room: react, answer, edit,
//! delete, send a file, look at a picture, save an attachment.
//!
//! Everything goes through the open room's SDK timeline, so the timeline shows the change at
//! once (the SDK's local echo) and the send queue carries it to the server. Encrypted rooms get
//! encrypted events and encrypted media from the SDK.

use std::path::{Path, PathBuf};

use gacast_core::{
    AudioClip, Event, EventId, ItemOpKind, MediaId, Message, PendingOp, RoomId, Thumbnail,
    TimelineId, VideoFile,
};
use matrix_sdk::{
    attachment::{AttachmentInfo, BaseAudioInfo, BaseFileInfo, BaseImageInfo, BaseVideoInfo},
    media::{MediaFormat, MediaRequestParameters},
    room::edit::EditedContent,
    ruma::{
        UInt,
        events::room::{
            MediaSource,
            message::{
                EmoteMessageEventContent, FormattedBody, MessageFormat, MessageType,
                NoticeMessageEventContent, RoomMessageEventContentWithoutRelation,
                TextMessageEventContent,
            },
        },
    },
};
use matrix_sdk_ui::{
    Timeline,
    timeline::{AttachmentConfig, AttachmentSource, TimelineEventItemId, TimelineItemKind},
};

use crate::{
    error::{Error, Result},
    service::{Inner, active_client, open_timeline},
    timeline,
};

/// The longest side of a picture handed to the UI, in pixels. Larger pictures are scaled down.
const PICTURE_SIDE: u32 = 1280;

/// The largest file the app reads into memory to send, in bytes.
const MAX_UPLOAD: u64 = 100 * 1024 * 1024;

/// The SDK's id of the item `id` of `tl`.
async fn sdk_id(tl: &Timeline, id: &TimelineId) -> Result<TimelineEventItemId> {
    sdk_event(tl, id).await.map(|(id, _)| id)
}

/// The SDK id of the event `id`, with its message type when it is a message.
pub(crate) async fn sdk_event(
    tl: &Timeline,
    id: &TimelineId,
) -> Result<(TimelineEventItemId, Option<MessageType>)> {
    tl.items()
        .await
        .iter()
        .find(|i| i.unique_id().0 == timeline::sdk_unique(id))
        .and_then(|i| match i.kind() {
            TimelineItemKind::Event(ev) => Some((
                ev.identifier(),
                ev.content().as_message().map(|m| m.msgtype().clone()),
            )),
            _ => None,
        })
        .ok_or_else(|| Error::other("err.unknown_message"))
}

/// The new content of an edit to a message of type `old`: an emote stays an emote and a
/// notice stays a notice, anything else is text. A message sent as one spoiler stays one.
fn edited_content(
    old: Option<&MessageType>,
    body: String,
) -> RoomMessageEventContentWithoutRelation {
    let formatted = match old {
        Some(MessageType::Text(t)) => t.formatted.as_ref(),
        Some(MessageType::Emote(t)) => t.formatted.as_ref(),
        Some(MessageType::Notice(t)) => t.formatted.as_ref(),
        _ => None,
    };
    let spoiler = formatted.is_some_and(|f| {
        f.format == MessageFormat::Html && crate::mention::is_whole_spoiler(&f.body)
    });
    if spoiler {
        let html = crate::mention::spoiler_html(
            &FormattedBody::markdown(&body)
                .map_or_else(|| crate::mention::plain_html(&body), |f| f.body),
        );
        let msgtype = match old {
            Some(MessageType::Emote(_)) => {
                MessageType::Emote(EmoteMessageEventContent::html(body, html))
            }
            Some(MessageType::Notice(_)) => {
                MessageType::Notice(NoticeMessageEventContent::html(body, html))
            }
            _ => MessageType::Text(TextMessageEventContent::html(body, html)),
        };
        return RoomMessageEventContentWithoutRelation::new(msgtype);
    }
    let msgtype = match old {
        Some(MessageType::Emote(_)) => MessageType::Emote(EmoteMessageEventContent::markdown(body)),
        Some(MessageType::Notice(_)) => {
            MessageType::Notice(NoticeMessageEventContent::markdown(body))
        }
        _ => MessageType::Text(TextMessageEventContent::markdown(body)),
    };
    RoomMessageEventContentWithoutRelation::new(msgtype)
}

fn finish_item(inner: &Inner, room: RoomId, item: TimelineId, kind: ItemOpKind, r: Result<()>) {
    let error = r.err().map(|e| {
        tracing::info!("{kind:?} failed: {e}");
        e.user_message()
    });
    inner.sink.send(Event::ItemOpFinished {
        room,
        item,
        kind,
        error,
    });
}

/// Adds or takes back the user's reaction `key` on `item`.
pub(crate) async fn toggle_reaction(inner: &Inner, room: RoomId, item: TimelineId, key: String) {
    let r = async {
        let tl = crate::service::item_timeline(inner, &room, &item).await?;
        let id = sdk_id(&tl, &item).await?;
        tl.toggle_reaction(&id, &key)
            .await
            .map(|_| ())
            .map_err(Error::external)
    }
    .await;
    finish_item(inner, room, item, ItemOpKind::React, r);
}

/// Replaces the text of the user's own message `item`, keeping its message type.
pub(crate) async fn edit(inner: &Inner, room: RoomId, item: TimelineId, body: String) {
    let r = async {
        let tl = crate::service::item_timeline(inner, &room, &item).await?;
        let (id, old) = sdk_event(&tl, &item).await?;
        let content = edited_content(old.as_ref(), body);
        tl.edit(&id, EditedContent::RoomMessage(content))
            .await
            .map_err(Error::external)
    }
    .await;
    finish_item(inner, room, item, ItemOpKind::Edit, r);
}

/// Redacts the user's own message `item`. A message that has not left yet is taken out of the
/// send queue instead.
pub(crate) async fn delete(inner: &Inner, room: RoomId, item: TimelineId) {
    let r = async {
        let tl = crate::service::item_timeline(inner, &room, &item).await?;
        let id = sdk_id(&tl, &item).await?;
        tl.redact(&id, None).await.map_err(Error::external)
    }
    .await;
    finish_item(inner, room, item, ItemOpKind::Delete, r);
}

/// Sends `body` as an answer to the event `to`. A send the queue refuses shows as a failed own
/// message, like any other text.
pub(crate) async fn reply(inner: &Inner, room: &RoomId, to: &EventId, body: &str) -> Result<()> {
    let (tl, local) = open_timeline(inner, room).await?;
    let to = matrix_sdk::ruma::EventId::parse(to.as_str()).map_err(Error::external)?;
    let content = RoomMessageEventContentWithoutRelation::text_markdown(body);
    if let Err(e) = tl.send_reply(content, to).await {
        let _ = local.send(timeline::Local::Fail {
            body: body.to_owned(),
            error: Message::with_error("err.external", e),
        });
    }
    Ok(())
}

/// The mime type of an audio file by its extension.
fn audio_mime(ext: &str) -> &'static str {
    match ext {
        "ogg" | "oga" | "opus" => "audio/ogg",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "flac" => "audio/flac",
        _ => "audio/wav",
    }
}

/// The mime type of a video file by its extension.
fn video_mime(ext: &str) -> &'static str {
    match ext {
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        _ => "video/mp4",
    }
}

/// The mime type of a file by its extension. Pictures, audio and video the app can show or
/// play are named; everything else is a plain file.
pub(crate) fn mime_of(path: &Path) -> mime::Mime {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    match ext.as_deref() {
        Some("png") => mime::IMAGE_PNG,
        Some("jpg" | "jpeg") => mime::IMAGE_JPEG,
        Some("gif") => mime::IMAGE_GIF,
        Some("webp") => "image/webp"
            .parse()
            .unwrap_or(mime::APPLICATION_OCTET_STREAM),
        Some("txt" | "log" | "md") => mime::TEXT_PLAIN,
        Some("pdf") => mime::APPLICATION_PDF,
        Some("json") => mime::APPLICATION_JSON,
        // Audio the app plays goes out as `m.audio`.
        Some(ext @ ("ogg" | "oga" | "opus" | "mp3" | "m4a" | "flac" | "wav")) => audio_mime(ext)
            .parse()
            .unwrap_or(mime::APPLICATION_OCTET_STREAM),
        // Videos go out as `m.video`; the receiver plays them through its FFmpeg.
        Some(ext @ ("mp4" | "m4v" | "mov" | "webm" | "mkv")) => video_mime(ext)
            .parse()
            .unwrap_or(mime::APPLICATION_OCTET_STREAM),
        _ => mime::APPLICATION_OCTET_STREAM,
    }
}

/// A file read from disk and ready to send.
struct Outgoing {
    bytes: Vec<u8>,
    name: String,
    mime: mime::Mime,
    info: AttachmentInfo,
    /// The first frame of a video, when the user's FFmpeg read it.
    thumbnail: Option<matrix_sdk::attachment::Thumbnail>,
}

/// How the user's FFmpeg names a local file: `file:` keeps a colon in the path from being
/// read as a protocol.
fn ffmpeg_path(path: &Path) -> String {
    format!("file:{}", path.display())
}

/// The length of the audio file at `path` by ffprobe, for a format the crate's own reader
/// does not know. `None` without FFmpeg.
fn probed_duration(path: &Path) -> Option<u64> {
    let ffmpeg = gacast_media::film::Ffmpeg::system()?;
    ffmpeg.probe(&ffmpeg_path(path)).ok()?.duration_ms
}

/// What the user's FFmpeg says about the video at `path`: its size and length, and its first
/// frame as a JPEG thumbnail. Without FFmpeg, or when it cannot read the file, the video goes
/// out with its size in bytes only and the receiver's player finds the rest.
fn video_facts(
    path: &Path,
    size: Option<UInt>,
) -> (BaseVideoInfo, Option<matrix_sdk::attachment::Thumbnail>) {
    let bare = BaseVideoInfo {
        size,
        ..BaseVideoInfo::default()
    };
    let Some(ffmpeg) = gacast_media::film::Ffmpeg::system() else {
        return (bare, None);
    };
    let url = ffmpeg_path(path);
    let info = match ffmpeg.probe(&url) {
        Ok(info) if info.has_video => info,
        Ok(_) => return (bare, None),
        Err(e) => {
            tracing::info!("ffprobe could not read the video to send: {e}");
            return (bare, None);
        }
    };
    let dims = info.size;
    let thumbnail = ffmpeg
        .poster(&url)
        .map_err(|e| tracing::info!("no thumbnail for the video to send: {e}"))
        .ok()
        .and_then(|frame| jpeg_thumbnail(&frame));
    let info = BaseVideoInfo {
        duration: info.duration_ms.map(std::time::Duration::from_millis),
        width: dims.map(|(w, _)| w.into()),
        height: dims.map(|(_, h)| h.into()),
        size,
        blurhash: None,
    };
    (info, thumbnail)
}

/// `frame` as a JPEG thumbnail.
fn jpeg_thumbnail(frame: &gacast_media::VideoFrame) -> Option<matrix_sdk::attachment::Thumbnail> {
    let rgba = image::RgbaImage::from_raw(frame.width, frame.height, frame.data.to_vec())?;
    let rgb = image::DynamicImage::ImageRgba8(rgba).to_rgb8();
    let mut data = Vec::new();
    rgb.write_to(
        &mut std::io::Cursor::new(&mut data),
        image::ImageFormat::Jpeg,
    )
    .ok()?;
    Some(matrix_sdk::attachment::Thumbnail {
        size: UInt::try_from(data.len() as u64).ok()?,
        data,
        content_type: mime::IMAGE_JPEG,
        width: frame.width.into(),
        height: frame.height.into(),
    })
}

/// Reads the file and says what it is. A picture the decoder cannot read goes out as a file.
fn read_attachment(path: &Path) -> Result<Outgoing> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| Error::other("err.attach_name"))?
        .to_owned();
    let meta = std::fs::metadata(path).map_err(|e| attach_error("err.attach_read", &name, e))?;
    if meta.len() > MAX_UPLOAD {
        return Err(Error::other(
            Message::new("err.attach_too_large").with("name", name),
        ));
    }
    let bytes = std::fs::read(path).map_err(|e| attach_error("err.attach_read", &name, e))?;
    let size = UInt::try_from(bytes.len() as u64).ok();
    let mut mime = mime_of(path);
    let mut thumbnail = None;
    let info = if mime.type_() == mime::IMAGE {
        match image::ImageReader::new(std::io::Cursor::new(&bytes))
            .with_guessed_format()
            .ok()
            .and_then(|r| r.into_dimensions().ok())
        {
            Some((width, height)) => AttachmentInfo::Image(BaseImageInfo {
                width: Some(width.into()),
                height: Some(height.into()),
                size,
                blurhash: None,
                is_animated: None,
            }),
            None => {
                mime = mime::APPLICATION_OCTET_STREAM;
                AttachmentInfo::File(BaseFileInfo { size })
            }
        }
    } else if mime.type_() == mime::AUDIO {
        // The length shows before the clip is played. The container says it, so nothing is
        // decoded here. A clip whose container does not say still goes, without one.
        let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
        // A format the crate's reader does not know, such as AAC in M4A, asks FFmpeg.
        let duration = std::fs::File::open(path)
            .ok()
            .and_then(|f| gacast_media::decode::duration_ms(f, ext.as_deref().map(audio_mime)))
            .or_else(|| probed_duration(path))
            .map(std::time::Duration::from_millis);
        AttachmentInfo::Audio(BaseAudioInfo {
            duration,
            size,
            waveform: None,
        })
    } else if mime.type_() == mime::VIDEO {
        let (info, poster) = video_facts(path, size);
        thumbnail = poster;
        AttachmentInfo::Video(info)
    } else {
        AttachmentInfo::File(BaseFileInfo { size })
    };
    Ok(Outgoing {
        bytes,
        name,
        mime,
        info,
        thumbnail,
    })
}

fn attach_error(id: &'static str, name: &str, e: impl std::fmt::Display) -> Error {
    Error::other(
        Message::new(id)
            .with("name", name.to_owned())
            .with("error", e.to_string()),
    )
}

/// The timeline an attachment for `room` goes out through: the open thread `root`'s, which
/// adds the `m.thread` relation with the in-reply-to fallback to its latest event, or the
/// room's.
async fn attachment_timeline(
    inner: &Inner,
    room: &RoomId,
    root: Option<&gacast_core::EventId>,
) -> Result<std::sync::Arc<matrix_sdk_ui::Timeline>> {
    let (tl, _) = match root {
        Some(root) => crate::service::open_thread(inner, room, root).await?,
        None => open_timeline(inner, room).await?,
    };
    Ok(tl)
}

/// The unstable MSC4193 key that marks a picture or a video as a spoiler. Cinny and the
/// mautrix Discord bridge read it; other clients show the media as usual.
pub(crate) const MEDIA_SPOILER: &str = "page.codeberg.everypizza.msc4193.spoiler";

/// The extra content of a media event: the spoiler mark for a picture or a video when the
/// user asked for one. MSC4193 covers no other file, so those go as they are.
pub(crate) fn spoiler_extra(
    spoiler: bool,
    info: &AttachmentInfo,
) -> Option<serde_json::Map<String, serde_json::Value>> {
    let media = matches!(info, AttachmentInfo::Image(_) | AttachmentInfo::Video(_));
    (spoiler && media).then(|| {
        serde_json::Map::from_iter([(MEDIA_SPOILER.to_owned(), serde_json::Value::Bool(true))])
    })
}

/// Reads the file at `path` and queues it for `room`, or for its open thread `thread`. The
/// send queue uploads it (encrypted in an encrypted room), and the timeline shows it as
/// sending from the start. With `spoiler` a picture or a video is marked as a spoiler.
pub(crate) async fn send_file(
    inner: &Inner,
    room: RoomId,
    path: PathBuf,
    thread: Option<gacast_core::EventId>,
    spoiler: bool,
) {
    let r = async {
        let tl = attachment_timeline(inner, &room, thread.as_ref()).await?;
        // FFmpeg may read a video here, so it runs on a blocking thread with the rest.
        let Outgoing {
            bytes,
            name: filename,
            mime,
            info,
            thumbnail,
        } = tokio::task::spawn_blocking(move || read_attachment(&path))
            .await
            .map_err(Error::external)??;
        let config = AttachmentConfig {
            extra_content: spoiler_extra(spoiler, &info),
            info: Some(info),
            thumbnail,
            ..AttachmentConfig::default()
        };
        tl.send_attachment(AttachmentSource::Data { bytes, filename }, mime, config)
            .use_send_queue()
            .await
            .map_err(Error::external)
    }
    .await;
    let error = r.err().map(|e| {
        tracing::info!("send file failed: {e}");
        e.user_message()
    });
    inner.sink.send(Event::OpFinished {
        op: PendingOp::SendFile,
        error,
    });
}

/// A picture pasted from the clipboard: `width * height` RGBA pixels, row by row.
pub(crate) struct Pasted {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Queues a pasted picture for `room` as `m.image`: a PNG made from its pixels on a blocking
/// thread, with its size, as a picture file goes, marked as a spoiler with `spoiler`.
pub(crate) async fn send_picture(
    inner: &Inner,
    room: RoomId,
    picture: Pasted,
    thread: Option<gacast_core::EventId>,
    spoiler: bool,
) {
    let r = async {
        let tl = attachment_timeline(inner, &room, thread.as_ref()).await?;
        let Pasted {
            name,
            width,
            height,
            rgba,
        } = picture;
        let bytes = tokio::task::spawn_blocking(move || encode_png(width, height, rgba))
            .await
            .map_err(Error::external)??;
        if bytes.len() as u64 > MAX_UPLOAD {
            return Err(Error::other(
                Message::new("err.attach_too_large").with("name", name),
            ));
        }
        let info = AttachmentInfo::Image(BaseImageInfo {
            width: Some(width.into()),
            height: Some(height.into()),
            size: UInt::try_from(bytes.len() as u64).ok(),
            blurhash: None,
            is_animated: None,
        });
        let config = AttachmentConfig {
            extra_content: spoiler_extra(spoiler, &info),
            info: Some(info),
            ..AttachmentConfig::default()
        };
        tl.send_attachment(
            AttachmentSource::Data {
                bytes,
                filename: name,
            },
            mime::IMAGE_PNG,
            config,
        )
        .use_send_queue()
        .await
        .map_err(Error::external)
    }
    .await;
    let error = r.err().map(|e| {
        tracing::info!("send pasted picture failed: {e}");
        e.user_message()
    });
    inner.sink.send(Event::OpFinished {
        op: PendingOp::SendFile,
        error,
    });
}

/// A PNG of `width * height` RGBA pixels.
fn encode_png(width: u32, height: u32, rgba: Vec<u8>) -> Result<Vec<u8>> {
    let picture = image::RgbaImage::from_raw(width, height, rgba)
        .ok_or_else(|| Error::other("err.paste_picture"))?;
    let mut out = std::io::Cursor::new(Vec::new());
    picture
        .write_to(&mut out, image::ImageFormat::Png)
        .map_err(Error::external)?;
    Ok(out.into_inner())
}

/// Queues a recorded voice message for `room`: `m.audio` as `audio/ogg` with the MSC3245
/// voice marker and the MSC1767 block of `duration_ms` and `waveform`. The SDK writes both
/// for a [`AttachmentInfo::Voice`]. It takes the waveform as 0 to 1 and scales it by 1024;
/// core's values are already on that scale, and `k / 1024` survives the round trip exactly.
pub(crate) async fn send_voice(
    inner: &Inner,
    room: RoomId,
    ogg: Vec<u8>,
    duration_ms: u64,
    waveform: Vec<u16>,
    thread: Option<gacast_core::EventId>,
) {
    let r = async {
        let tl = attachment_timeline(inner, &room, thread.as_ref()).await?;
        let info = AttachmentInfo::Voice(voice_info(ogg.len(), duration_ms, &waveform));
        let config = AttachmentConfig {
            info: Some(info),
            ..AttachmentConfig::default()
        };
        let mime: mime::Mime = "audio/ogg".parse().map_err(Error::external)?;
        tl.send_attachment(
            AttachmentSource::Data {
                bytes: ogg,
                filename: VOICE_FILE_NAME.to_owned(),
            },
            mime,
            config,
        )
        .use_send_queue()
        .await
        .map_err(Error::external)
    }
    .await;
    let error = r.err().map(|e| {
        tracing::info!("send voice failed: {e}");
        e.user_message()
    });
    inner.sink.send(Event::OpFinished {
        op: PendingOp::SendVoice,
        error,
    });
}

/// The file name a voice message goes out with, as its `body`.
pub(crate) const VOICE_FILE_NAME: &str = "voice-message.ogg";

fn voice_info(size: usize, duration_ms: u64, waveform: &[u16]) -> BaseAudioInfo {
    BaseAudioInfo {
        duration: Some(std::time::Duration::from_millis(duration_ms)),
        size: UInt::try_from(size as u64).ok(),
        waveform: Some(
            waveform
                .iter()
                .map(|v| f32::from((*v).min(1024)) / 1024.0)
                .collect(),
        ),
    }
}

/// The source and file name of the attachment a message of `tl` carries, found by `pick`.
async fn find_media(
    tl: &Timeline,
    pick: impl Fn(&str, &MediaSource) -> bool,
) -> Option<(MediaSource, String)> {
    tl.items().await.iter().find_map(|i| {
        let TimelineItemKind::Event(ev) = i.kind() else {
            return None;
        };
        // A sticker carries its picture outside a message type.
        if let matrix_sdk_ui::timeline::TimelineItemContent::MsgLike(m) = ev.content()
            && let matrix_sdk_ui::timeline::MsgLikeKind::Sticker(sticker) = &m.kind
        {
            let content = sticker.content();
            let source = MediaSource::from(content.source.clone());
            return pick(&i.unique_id().0, &source).then(|| (source, content.body.clone()));
        }
        let msgtype = ev.content().as_message()?.msgtype();
        // A video's poster is fetched like a picture.
        [timeline::media_of(msgtype), timeline::thumbnail_of(msgtype)]
            .into_iter()
            .flatten()
            .find(|(source, _)| pick(&i.unique_id().0, source))
            .map(|(source, name)| (source.clone(), name.to_owned()))
    })
}

pub(crate) async fn media_bytes(inner: &Inner, source: MediaSource) -> Result<Vec<u8>> {
    let client = active_client(inner).await?;
    let request = MediaRequestParameters {
        source,
        format: MediaFormat::File,
    };
    Ok(client.media().get_media_content(&request, true).await?)
}

/// Limits concurrent auto-loaded images/stickers to cap memory pressure on image-heavy rooms.
static MEDIA_LOADS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);

/// Maximum image dimensions and decoder buffer allocation (guards against decompression bombs).
const MAX_IMAGE_SIDE: u32 = 8192;
const MAX_IMAGE_ALLOC: u64 = 64 * 1024 * 1024;
/// Maximum byte length of auto-fetched image/avatar/preview downloads.
pub const MAX_AUTO_MEDIA_BYTES: usize = 32 * 1024 * 1024;

/// Decodes an image with strict dimension and memory limits to guard against decompression bombs.
pub fn decode_bounded_image(bytes: &[u8]) -> Result<image::DynamicImage> {
    if bytes.len() > MAX_AUTO_MEDIA_BYTES {
        return Err(Error::external("media exceeds maximum allowed size"));
    }
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(Error::external)?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_SIDE);
    limits.max_image_height = Some(MAX_IMAGE_SIDE);
    limits.max_alloc = Some(MAX_IMAGE_ALLOC);
    reader.limits(limits);
    reader.decode().map_err(Error::external)
}

/// Decodes a picture and scales it down to fit [`PICTURE_SIDE`].
fn decode_picture(bytes: &[u8]) -> Result<Thumbnail> {
    decode_scaled(bytes, PICTURE_SIDE)
}

/// Decodes a picture and scales it down to fit `side` by `side`.
pub fn decode_scaled(bytes: &[u8], side: u32) -> Result<Thumbnail> {
    let img = decode_bounded_image(bytes)?;
    let img = if img.width() > side || img.height() > side {
        img.thumbnail(side, side)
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

/// Fetches and decodes the picture `media` of the open room. An encrypted picture is
/// decrypted with the key its message carries.
pub(crate) async fn load_media(inner: &Inner, room: RoomId, media: MediaId) {
    let result = async {
        let _turn = MEDIA_LOADS.acquire().await.map_err(Error::external)?;
        let (tl, _) = open_timeline(inner, &room).await?;
        let (source, _) = find_media(&tl, |_, s| timeline::media_id(s) == media)
            .await
            .ok_or_else(|| Error::other("err.unknown_media"))?;
        let bytes = media_bytes(inner, source).await?;
        tokio::task::spawn_blocking(move || decode_picture(&bytes))
            .await
            .map_err(Error::external)?
    }
    .await
    .map_err(|e| {
        tracing::info!("load media failed: {e}");
        e.user_message()
    });
    inner.sink.send(Event::MediaLoaded { media, result });
}

/// Fetches and decodes the audio clip `media` of the open room to 48 kHz mono samples. An
/// encrypted clip is decrypted with the key its message carries. Decoding runs on a blocking
/// thread.
pub(crate) async fn load_audio(inner: &Inner, room: RoomId, media: MediaId) {
    let result = async {
        let (tl, _) = open_timeline(inner, &room).await?;
        let pick = |_: &str, s: &MediaSource| timeline::media_id(s) == media;
        let mut found = find_media(&tl, pick).await;
        // A reply in the thread panel is not in the main timeline.
        if found.is_none()
            && let Some(thread) = crate::service::open_thread_timeline(inner, &room).await
        {
            found = find_media(&thread, pick).await;
        }
        let (source, name) = found.ok_or_else(|| Error::other("err.unknown_media"))?;
        let bytes = media_bytes(inner, source).await?;
        tokio::task::spawn_blocking(move || decode_audio(bytes, &name))
            .await
            .map_err(Error::external)?
    }
    .await
    .map_err(|e| {
        tracing::info!("load audio failed: {e}");
        e.user_message()
    });
    inner.sink.send(Event::AudioLoaded { media, result });
}

/// Fetches the video `media` of the open room, or of its open thread. An encrypted video is
/// decrypted with the key its message carries. The app's player decodes it with FFmpeg.
pub(crate) async fn load_video(inner: &Inner, room: RoomId, media: MediaId) {
    let result = async {
        let (tl, _) = open_timeline(inner, &room).await?;
        let pick = |_: &str, s: &MediaSource| timeline::media_id(s) == media;
        let mut found = find_media(&tl, pick).await;
        if found.is_none()
            && let Some(thread) = crate::service::open_thread_timeline(inner, &room).await
        {
            found = find_media(&thread, pick).await;
        }
        let (source, _) = found.ok_or_else(|| Error::other("err.unknown_media"))?;
        let bytes = media_bytes(inner, source).await?;
        Ok::<_, Error>(VideoFile {
            bytes: bytes.into(),
        })
    }
    .await
    .map_err(|e| {
        tracing::info!("load video failed: {e}");
        e.user_message()
    });
    inner.sink.send(Event::VideoLoaded { media, result });
}

/// Decodes an audio file. The content decides the format; the name is only a hint.
///
/// A clip the crate's own decoder cannot read, AAC in M4A among them since gacast ships no
/// patented codec, goes to the user's FFmpeg. Without FFmpeg the error says to install it.
pub(crate) fn decode_audio(bytes: Vec<u8>, name: &str) -> Result<AudioClip> {
    use gacast_media::DecodeError;
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    let mime = ext.as_deref().map(audio_mime);
    let shared: std::sync::Arc<[u8]> = bytes.into();
    let own = match gacast_media::decode(shared.to_vec(), mime) {
        Ok(pcm) => {
            return Ok(AudioClip {
                samples: pcm.samples.into(),
            });
        }
        // A file that holds no sound holds none for FFmpeg either.
        Err(DecodeError::Empty) => return Err(Error::other("err.audio_decode")),
        Err(e) => e,
    };
    tracing::info!("audio did not decode ({own}), asking FFmpeg");
    let Some(ffmpeg) = gacast_media::film::Ffmpeg::system() else {
        // A file named as a format the crate reads itself is broken; FFmpeg would not help.
        let own_format = matches!(
            ext.as_deref(),
            Some("ogg" | "oga" | "opus" | "mp3" | "flac" | "wav")
        );
        return Err(Error::other(match own {
            DecodeError::Unsupported(_) if !own_format => "err.audio_needs_ffmpeg",
            _ => "err.audio_decode",
        }));
    };
    let samples = ffmpeg.audio(shared).map_err(|e| {
        tracing::info!("FFmpeg did not decode the audio either: {e}");
        Error::other("err.audio_decode")
    })?;
    if samples.is_empty() {
        return Err(Error::other("err.audio_decode"));
    }
    Ok(AudioClip {
        samples: samples.into(),
    })
}

fn is_bidi_format(c: char) -> bool {
    matches!(
        c,
        '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
    )
}

fn is_windows_reserved_stem(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("");
    matches!(
        stem.to_ascii_lowercase().as_str(),
        "con"
            | "prn"
            | "aux"
            | "nul"
            | "com1"
            | "com2"
            | "com3"
            | "com4"
            | "com5"
            | "com6"
            | "com7"
            | "com8"
            | "com9"
            | "lpt1"
            | "lpt2"
            | "lpt3"
            | "lpt4"
            | "lpt5"
            | "lpt6"
            | "lpt7"
            | "lpt8"
            | "lpt9"
    )
}

/// Truncates `s` to at most `max` bytes on a UTF-8 character boundary.
fn truncate_bytes(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// A path in `dir` for a new file called `name`: the name itself, or `stem (n).ext` when that
/// exists. Path separators, Windows drive/ADS/wildcard characters, Unicode BiDi overrides,
/// Windows reserved device names, and leading/trailing dots are neutralized so a message cannot
/// write outside the folder, spoof an extension, or make a hidden file.
fn free_path(dir: &Path, name: &str) -> Option<PathBuf> {
    let clean: String = name
        .chars()
        .filter(|&c| !is_bidi_format(c))
        .map(|c| {
            if matches!(
                c,
                '/' | '\\' | '\0' | ':' | '*' | '?' | '"' | '<' | '>' | '|'
            ) || c.is_control()
            {
                '_'
            } else {
                c
            }
        })
        .collect();
    let clean = clean
        .trim()
        .trim_start_matches('.')
        .trim_end_matches(['.', ' '])
        .to_owned();
    let mut clean = if clean.is_empty() {
        "file".to_owned()
    } else {
        clean
    };
    if is_windows_reserved_stem(&clean) {
        clean.insert(0, '_');
    }
    let as_path = Path::new(&clean);
    let stem = truncate_bytes(as_path.file_stem()?.to_str()?, 160).to_owned();
    let ext = as_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| truncate_bytes(e, 32).to_owned())
        .filter(|e| !e.is_empty());
    let base_name = match &ext {
        Some(ext) => format!("{stem}.{ext}"),
        None => stem.clone(),
    };
    (0..1000u32)
        .filter_map(|n| {
            let file = match (n, &ext) {
                (0, _) => base_name.clone(),
                (n, Some(ext)) => format!("{stem} ({n}).{ext}"),
                (n, None) => format!("{stem} ({n})"),
            };
            let rel = Path::new(&file);
            let mut comps = rel.components();
            if !matches!(comps.next(), Some(std::path::Component::Normal(_)))
                || comps.next().is_some()
            {
                return None;
            }
            let candidate = dir.join(rel);
            (candidate.parent() == Some(dir)).then_some(candidate)
        })
        .find(|p| !p.exists())
}

/// Writes the attachment of `item` to the downloads folder and says where.
pub(crate) async fn save_attachment(inner: &Inner, room: RoomId, item: TimelineId) {
    let result = async {
        let dir = inner
            .config
            .download_dir
            .clone()
            .ok_or_else(|| Error::other("err.no_download_dir"))?;
        let tl = crate::service::item_timeline(inner, &room, &item).await?;
        let pick = |id: &str, _: &MediaSource| id == timeline::sdk_unique(&item);
        let found = find_media(&tl, pick).await;
        let (source, name) = found.ok_or_else(|| Error::other("err.unknown_media"))?;
        let bytes = media_bytes(inner, source).await?;
        tokio::task::spawn_blocking(move || {
            std::fs::create_dir_all(&dir).map_err(|e| attach_error("err.attach_save", &name, e))?;
            let path = free_path(&dir, &name).ok_or_else(|| {
                Error::other(Message::new("err.attach_no_name").with("name", name.clone()))
            })?;
            // `create_new` + mode 0600 on Unix: never overwrite an existing file or expose
            // decrypted attachments to other local users.
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options
                .open(&path)
                .map_err(|e| attach_error("err.attach_save", &name, e))?;
            std::io::Write::write_all(&mut file, &bytes)
                .map_err(|e| attach_error("err.attach_save", &name, e))?;
            Ok::<_, Error>(path.display().to_string())
        })
        .await
        .map_err(Error::external)?
    }
    .await
    .map_err(|e| {
        tracing::info!("save attachment failed: {e}");
        e.user_message()
    });
    inner
        .sink
        .send(Event::AttachmentSaved { room, item, result });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_edit_keeps_the_message_type() {
        let emote = MessageType::Emote(EmoteMessageEventContent::plain("waves"));
        let notice = MessageType::Notice(NoticeMessageEventContent::plain("build ok"));
        let kind = |old| {
            edited_content(old, "new".into())
                .msgtype
                .msgtype()
                .to_owned()
        };
        assert_eq!(kind(Some(&emote)), "m.emote");
        assert_eq!(kind(Some(&notice)), "m.notice");
        assert_eq!(kind(None), "m.text");
    }

    #[test]
    fn an_edit_of_a_spoiler_stays_a_spoiler() {
        let html = |c: RoomMessageEventContentWithoutRelation| match c.msgtype {
            MessageType::Text(t) => t.formatted.map(|f| f.body),
            other => panic!("not text: {other:?}"),
        };
        let spoiler = MessageType::Text(TextMessageEventContent::html(
            "old",
            crate::mention::spoiler_html("old"),
        ));
        assert_eq!(
            html(edited_content(Some(&spoiler), "new\nwords".into())).as_deref(),
            Some("<span data-mx-spoiler>new<br>words</span>")
        );
        // A message with a spoiler in it is no spoiler as a whole: its edit is plain Markdown.
        let partly = MessageType::Text(TextMessageEventContent::html(
            "a b",
            "a <span data-mx-spoiler>b</span>",
        ));
        assert_eq!(html(edited_content(Some(&partly), "new".into())), None);
    }

    #[test]
    fn only_pictures_and_videos_carry_the_spoiler_mark() {
        let image = AttachmentInfo::Image(BaseImageInfo::default());
        let video = AttachmentInfo::Video(BaseVideoInfo::default());
        let file = AttachmentInfo::File(BaseFileInfo::default());
        let audio = AttachmentInfo::Audio(BaseAudioInfo::default());
        let marked = spoiler_extra(true, &image).expect("marked");
        assert_eq!(
            marked.get(MEDIA_SPOILER),
            Some(&serde_json::Value::Bool(true))
        );
        assert!(spoiler_extra(true, &video).is_some());
        assert!(spoiler_extra(true, &file).is_none());
        assert!(spoiler_extra(true, &audio).is_none());
        assert!(spoiler_extra(false, &image).is_none());
    }

    #[test]
    fn pictures_are_named_by_extension_and_the_rest_is_a_file() {
        assert_eq!(mime_of(Path::new("a.PNG")), mime::IMAGE_PNG);
        assert_eq!(mime_of(Path::new("a.jpeg")), mime::IMAGE_JPEG);
        assert_eq!(mime_of(Path::new("a.webp")).essence_str(), "image/webp");
        assert_eq!(mime_of(Path::new("a.bin")), mime::APPLICATION_OCTET_STREAM);
        assert_eq!(mime_of(Path::new("noext")), mime::APPLICATION_OCTET_STREAM);
    }

    #[test]
    fn a_saved_file_never_leaves_the_folder_or_replaces_another() {
        let dir = tempfile::tempdir().unwrap();
        let first = free_path(dir.path(), "notes.txt").unwrap();
        assert_eq!(first, dir.path().join("notes.txt"));
        std::fs::write(&first, b"x").unwrap();
        assert_eq!(
            free_path(dir.path(), "notes.txt").unwrap(),
            dir.path().join("notes (1).txt")
        );
        let escaped = free_path(dir.path(), "../../etc/passwd").unwrap();
        assert_eq!(escaped.parent().unwrap(), dir.path());
        let hidden = free_path(dir.path(), ".bashrc").unwrap();
        assert_eq!(hidden, dir.path().join("bashrc"));
        assert_eq!(free_path(dir.path(), "").unwrap(), dir.path().join("file"));
    }

    #[test]
    fn a_picture_that_does_not_decode_goes_out_as_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let fake = dir.path().join("broken.png");
        std::fs::write(&fake, b"not a png").unwrap();
        let Outgoing {
            name, mime, info, ..
        } = read_attachment(&fake).unwrap();
        assert_eq!(name, "broken.png");
        assert_eq!(mime, mime::APPLICATION_OCTET_STREAM);
        assert!(matches!(info, AttachmentInfo::File(_)));

        let real = dir.path().join("dot.png");
        image::RgbaImage::from_pixel(3, 2, image::Rgba([1, 2, 3, 255]))
            .save(&real)
            .unwrap();
        let Outgoing { mime, info, .. } = read_attachment(&real).unwrap();
        assert_eq!(mime, mime::IMAGE_PNG);
        let AttachmentInfo::Image(info) = info else {
            panic!("not an image");
        };
        assert_eq!(
            (info.width, info.height),
            (Some(3u32.into()), Some(2u32.into()))
        );
    }

    #[test]
    fn an_audio_file_says_its_length_from_its_container() {
        let dir = tempfile::tempdir().unwrap();
        let clip = dir.path().join("tone.opus");
        std::fs::write(&clip, include_bytes!("../tests/fixtures/tone.opus")).unwrap();
        let Outgoing { mime, info, .. } = read_attachment(&clip).unwrap();
        assert_eq!(mime.essence_str(), "audio/ogg");
        let AttachmentInfo::Audio(info) = info else {
            panic!("not audio");
        };
        let ms = info.duration.unwrap().as_millis();
        assert!((250..=400).contains(&ms), "{ms} ms");

        let broken = dir.path().join("broken.ogg");
        std::fs::write(&broken, b"these bytes are no Ogg stream at all").unwrap();
        let Outgoing { info, .. } = read_attachment(&broken).unwrap();
        assert!(matches!(
            info,
            AttachmentInfo::Audio(BaseAudioInfo { duration: None, .. })
        ));
    }

    /// The user's FFmpeg, or `None` to skip outside CI.
    fn ffmpeg() -> Option<gacast_media::film::Ffmpeg> {
        let found = gacast_media::film::Ffmpeg::system();
        if found.is_none() {
            assert!(std::env::var_os("CI").is_none(), "CI must have ffmpeg");
            eprintln!("no ffmpeg on PATH, skipping");
        }
        found
    }

    const TONE_M4A: &[u8] = include_bytes!("../../gacast-media/fixtures/tone.m4a");

    #[test]
    fn an_aac_clip_decodes_and_says_its_length_through_ffmpeg() {
        if ffmpeg().is_none() {
            return;
        }
        let clip = decode_audio(TONE_M4A.to_vec(), "tone.m4a").unwrap();
        let ms = clip.duration_ms();
        assert!((250..=400).contains(&ms), "{ms} ms");

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tone.m4a");
        std::fs::write(&path, TONE_M4A).unwrap();
        let Outgoing { mime, info, .. } = read_attachment(&path).unwrap();
        assert_eq!(mime.essence_str(), "audio/mp4");
        let AttachmentInfo::Audio(info) = info else {
            panic!("not audio");
        };
        let ms = info.duration.unwrap().as_millis();
        assert!((250..=400).contains(&ms), "{ms} ms");
    }

    #[test]
    fn a_broken_clip_of_a_known_format_does_not_ask_for_ffmpeg() {
        let e = decode_audio(b"no ogg".to_vec(), "broken.ogg").unwrap_err();
        assert_eq!(e.user_message().id(), "err.audio_decode");
    }

    #[test]
    fn a_video_goes_out_with_its_size_length_and_first_frame() {
        let Some(ffmpeg) = ffmpeg() else { return };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("walk.mp4");
        let status = std::process::Command::new(ffmpeg.path())
            .args(["-v", "error", "-nostdin", "-f", "lavfi", "-i"])
            .arg("color=c=red:s=160x90:r=25:d=2")
            .args(["-c:v", "mpeg4"])
            .arg(&path)
            .status()
            .unwrap();
        assert!(status.success());
        let Outgoing {
            mime,
            info,
            thumbnail,
            ..
        } = read_attachment(&path).unwrap();
        assert_eq!(mime.essence_str(), "video/mp4");
        let AttachmentInfo::Video(info) = info else {
            panic!("not a video");
        };
        assert_eq!(
            (info.width, info.height),
            (Some(160u32.into()), Some(90u32.into()))
        );
        let ms = info.duration.unwrap().as_millis();
        assert!((1900..=2100).contains(&ms), "{ms} ms");
        let thumbnail = thumbnail.expect("the first frame");
        assert_eq!(thumbnail.content_type, mime::IMAGE_JPEG);
        let jpeg = image::load_from_memory(&thumbnail.data).unwrap().to_rgb8();
        assert_eq!(jpeg.dimensions(), (160, 90));
        let [r, g, b] = jpeg.get_pixel(80, 45).0;
        assert!(r > 200 && g < 60 && b < 60, "{r} {g} {b}");
    }

    #[test]
    fn a_video_ffmpeg_cannot_read_still_goes_with_its_size_in_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("broken.mp4");
        std::fs::write(&path, b"no film").unwrap();
        let Outgoing {
            info, thumbnail, ..
        } = read_attachment(&path).unwrap();
        let AttachmentInfo::Video(info) = info else {
            panic!("not a video");
        };
        assert_eq!(info.size, Some(7u32.into()));
        assert_eq!((info.width, info.duration), (None, None));
        assert!(thumbnail.is_none());
    }

    #[test]
    fn large_pictures_are_scaled_to_fit() {
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(PICTURE_SIDE * 2, 10, image::Rgba([9, 9, 9, 255]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let t = decode_picture(&png).unwrap();
        assert_eq!(t.width, PICTURE_SIDE);
        assert!(decode_picture(b"junk").is_err());
    }

    #[test]
    fn free_path_neutralizes_traversal_windows_reserved_ads_and_bidi() {
        let dir = tempfile::tempdir().unwrap();
        for name in [
            "../escape.txt",
            "D:evil.exe",
            "file:ads.txt",
            "CON.txt",
            "NUL",
            "invoice_\u{202E}fdp.exe",
            "trailing. . ",
        ] {
            let p = free_path(dir.path(), name).expect("sanitized fallback path");
            assert_eq!(
                p.parent(),
                Some(dir.path()),
                "escaped dir for {name:?}: {p:?}"
            );
            let fname = p.file_name().unwrap().to_str().unwrap();
            assert!(!fname.contains(':'), "colon left in {fname:?}");
            assert!(!fname.contains('\u{202E}'), "bidi left in {fname:?}");
            assert!(
                !fname.ends_with(['.', ' ']),
                "trailing dot/space in {fname:?}"
            );
            let stem = fname.split('.').next().unwrap_or("");
            assert!(
                !matches!(
                    stem.to_ascii_uppercase().as_str(),
                    "CON" | "NUL" | "PRN" | "AUX"
                ),
                "reserved device stem in {fname:?}"
            );
        }
    }
}
