//! Video files through the system's FFmpeg.
//!
//! gacast ships no video decoder. H.264, H.265 and AAC are under patent licensing, so neither
//! the binary nor the AppImage carries them. [`Ffmpeg::find`] looks for the `ffmpeg` and
//! `ffprobe` programs the user installed, and every decode runs in one of them. Whatever
//! codecs that FFmpeg has, gacast plays; one it lacks is a [`FilmError::Codec`].
//!
//! The decrypted file never touches the disk. [`serve`] hands it to FFmpeg over HTTP on the
//! loopback interface, under a random path, with byte ranges, so FFmpeg can seek in it. An MP4
//! whose index sits at its end cannot be read from a pipe, so a pipe is not enough.
//!
//! A film plays as two parts:
//! - [`Ffmpeg::soundtrack`] decodes the whole sound to 48 kHz mono, like an audio clip. A
//!   film without sound gets silence of its length. [`crate::Playback`] plays it, so pause,
//!   seek, the speakers and their level work as they do for a clip, and the playback is the
//!   film's clock.
//! - [`Projector`] follows that clock with a running FFmpeg that writes frames, and puts the
//!   frame that is due into a [`FrameSlot`]. A seek starts FFmpeg again at the new place.
//!
//! [`Ffmpeg::poster`] decodes the first frame, so the film has a picture before it plays and a
//! codec FFmpeg lacks shows up before any sound plays.

mod projector;
mod serve;
mod y4m;

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub use projector::Projector;
pub use serve::{Served, serve};

use crate::{SAMPLE_RATE, VideoFrame};

/// The environment variable that names the `ffmpeg` program. `ffprobe` is looked for beside
/// it.
pub const FFMPEG_ENV: &str = "GACAST_FFMPEG";

/// The longest film gacast plays: its sound is decoded whole, about 5.8 MB a minute.
pub const MAX_FILM_MS: u64 = 30 * 60 * 1000;

/// Container demuxers FFmpeg/ffprobe may select. Playlist, manifest and script demuxers (`hls`,
/// `dash`, `concat`, `sdp`, `subfile`, `crypto`, `rtp`, `rtsp`, etc.) are deliberately excluded
/// so an untrusted attachment cannot trigger outbound network requests (SSRF) or local file reads.
const FORMAT_WHITELIST: &str = "mov,mp4,m4a,3gp,3g2,mj2,matroska,webm,ogg,mp3,flac,wav,avi,asf,flv,mpeg,mpegts,mxf,aiff,aac,ac3,opus";

/// Maximum bytes read from `ffprobe` stdout, `ffmpeg` poster stdout, and stderr.
const MAX_PROBE_OUT: usize = 2 * 1024 * 1024;
const MAX_POSTER_OUT: usize = 16 * 1024 * 1024;
const MAX_STDERR: usize = 64 * 1024;
/// Maximum wall-clock time for synchronous FFmpeg/ffprobe helpers.
const PROBE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);
const SOUND_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

/// The proxy settings FFmpeg reads, in both spellings.
const PROXY_VARS: [&str; 6] = [
    "http_proxy",
    "HTTP_PROXY",
    "https_proxy",
    "HTTPS_PROXY",
    "all_proxy",
    "ALL_PROXY",
];

/// Frames a second at most. A faster film loses frames, a slower one keeps its rate.
const MAX_FPS: f64 = 30.0;

/// The longest side of a decoded frame, in pixels. Larger films are scaled down.
pub const MAX_SIDE: u32 = 720;

/// Why a film does not play.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum FilmError {
    /// No `ffmpeg` or `ffprobe` was found.
    #[error("FFmpeg is not installed")]
    Missing,
    /// FFmpeg could not read the file or lacks its codec. Holds FFmpeg's last words.
    #[error("FFmpeg could not decode the video: {0}")]
    Codec(String),
    /// The file has no picture.
    #[error("the file holds no video")]
    NoVideo,
    /// The file has no sound.
    #[error("the file holds no audio")]
    NoAudio,
    /// Longer than [`MAX_FILM_MS`].
    #[error("the video is longer than {} minutes", MAX_FILM_MS / 60_000)]
    TooLong,
    /// The program did not start or its output broke off.
    #[error("FFmpeg failed: {0}")]
    Io(String),
}

/// What [`Ffmpeg::probe`] read from the container.
#[derive(Debug, Clone, PartialEq)]
pub struct FilmInfo {
    /// Length in milliseconds, when the container says.
    pub duration_ms: Option<u64>,
    pub has_audio: bool,
    pub has_video: bool,
    /// Frames a second of the first video stream, when it says.
    pub fps: Option<f64>,
    /// Width and height of the first video stream as it shows: a phone video turned a
    /// quarter has them swapped from how it is stored.
    pub size: Option<(u32, u32)>,
}

/// Starts a program. The platform crate passes one that keeps a console window from opening
/// on Windows; tests pass [`plain`].
pub type Spawn = fn(&Path) -> Command;

/// A [`Spawn`] that is just [`Command::new`].
#[must_use]
pub fn plain(program: &Path) -> Command {
    Command::new(program)
}

/// The [`Spawn`] that [`Ffmpeg::system`] uses, set once by the app.
static SPAWN: std::sync::OnceLock<Spawn> = std::sync::OnceLock::new();

/// Makes `spawn` start every FFmpeg that [`Ffmpeg::system`] finds. The app calls it at start
/// with the platform's hook; crates without access to the platform crate then get it too. A
/// second call is ignored.
pub fn set_spawn(spawn: Spawn) {
    let _ = SPAWN.set(spawn);
}

/// The user's FFmpeg.
#[derive(Debug, Clone)]
pub struct Ffmpeg {
    ffmpeg: PathBuf,
    ffprobe: PathBuf,
    spawn: Spawn,
}

/// The names the programs may have: with `.exe` on Windows, without elsewhere.
fn names(program: &str) -> [String; 2] {
    [program.to_owned(), format!("{program}.exe")]
}

/// The first of `dirs` that holds `program`.
fn find_in(dirs: impl IntoIterator<Item = PathBuf>, program: &str) -> Option<PathBuf> {
    dirs.into_iter().find_map(|dir| {
        names(program)
            .into_iter()
            .map(|name| dir.join(name))
            .find(|path| path.is_file())
    })
}

/// `program` beside `ffmpeg`, with the same extension.
fn sibling(ffmpeg: &Path, program: &str) -> Option<PathBuf> {
    let dir = ffmpeg.parent()?;
    let mut path = dir.join(program);
    if let Some(ext) = ffmpeg.extension() {
        path.set_extension(ext);
    }
    path.is_file().then_some(path)
}

impl Ffmpeg {
    /// [`Ffmpeg::find`] with the hook given to [`set_spawn`], or [`plain`] without one.
    #[must_use]
    pub fn system() -> Option<Self> {
        Self::find(SPAWN.get().copied().unwrap_or(plain))
    }

    /// The FFmpeg named by [`FFMPEG_ENV`], else the first on `PATH`. Apps started from a
    /// desktop on macOS get a short `PATH`, so Homebrew's folders are looked at too.
    #[must_use]
    pub fn find(spawn: Spawn) -> Option<Self> {
        if let Some(ffmpeg) = std::env::var_os(FFMPEG_ENV).map(PathBuf::from) {
            let ffprobe = sibling(&ffmpeg, "ffprobe")?;
            return ffmpeg.is_file().then_some(Self {
                ffmpeg,
                ffprobe,
                spawn,
            });
        }
        let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
            .map(|p| std::env::split_paths(&p).collect())
            .unwrap_or_default();
        dirs.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from));
        let ffmpeg = find_in(dirs.iter().cloned(), "ffmpeg")?;
        let ffprobe = sibling(&ffmpeg, "ffprobe").or_else(|| find_in(dirs, "ffprobe"))?;
        Some(Self {
            ffmpeg,
            ffprobe,
            spawn,
        })
    }

    /// The `ffmpeg` program.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.ffmpeg
    }

    /// `program` with no proxy: FFmpeg honours `http_proxy`, which would send the loopback
    /// request, and the secret path in it, to the proxy.
    fn command(&self, program: &Path) -> Command {
        let mut cmd = (self.spawn)(program);
        for var in PROXY_VARS {
            cmd.env_remove(var);
        }
        cmd.env("no_proxy", "127.0.0.1");
        cmd
    }

    fn ffmpeg(&self) -> Command {
        let mut cmd = self.command(&self.ffmpeg);
        cmd.args(["-hide_banner", "-nostdin", "-v", "error"]);
        cmd
    }

    /// Restricts protocols and demuxers for `input`. Loopback HTTP URLs from [`serve`] allow only
    /// `http,tcp`; local file paths allow only `file`. Non-loopback URLs and FFmpeg protocol
    /// prefixes (such as `concat:`, `subfile:`, `https://`) are rejected.
    fn restrict_input(cmd: &mut Command, input: &str) -> Result<(), FilmError> {
        let protocols = if input.starts_with("http://127.0.0.1:") {
            "http,tcp"
        } else if input.starts_with("file:") && !input.starts_with("file://") {
            "file"
        } else if input.contains("://") || has_protocol_prefix(input) {
            return Err(FilmError::Codec("remote media URLs are not allowed".into()));
        } else {
            "file"
        };
        cmd.args([
            "-protocol_whitelist",
            protocols,
            "-format_whitelist",
            FORMAT_WHITELIST,
        ]);
        Ok(())
    }

    /// Reads the length and the streams of the film at `url`.
    ///
    /// # Errors
    ///
    /// If ffprobe does not run or cannot read the file.
    pub fn probe(&self, url: &str) -> Result<FilmInfo, FilmError> {
        let mut cmd = self.command(&self.ffprobe);
        cmd.args([
            "-hide_banner",
            "-v",
            "error",
            "-of",
            "json",
            // Whole sections: older ffprobes refuse entry names they do not know, such as the
            // side data that carries a video's rotation.
            "-show_streams",
            "-show_format",
        ]);
        Self::restrict_input(&mut cmd, url)?;
        cmd.args(["-i", url]);
        let out = run(cmd, MAX_PROBE_OUT, PROBE_TIMEOUT)?;
        parse_probe(&out)
    }

    /// The whole sound of the film at `url` as 48 kHz mono, or silence of its length when it
    /// has none.
    ///
    /// # Errors
    ///
    /// If FFmpeg cannot decode it, or the film is longer than [`MAX_FILM_MS`] or has no
    /// length.
    pub fn soundtrack(&self, url: &str, info: &FilmInfo) -> Result<Vec<i16>, FilmError> {
        if info.duration_ms.is_some_and(|d| d > MAX_FILM_MS) {
            return Err(FilmError::TooLong);
        }
        if !info.has_audio {
            let ms = info
                .duration_ms
                .ok_or_else(|| FilmError::Codec("the video has no length".into()))?;
            return Ok(vec![0; ms_to_samples(ms)]);
        }
        self.sound(url)
    }

    /// Decodes an audio file the crate's own decoder cannot read, an AAC clip in M4A among
    /// them, to 48 kHz mono. The file is served on the loopback interface like a film, so a
    /// container with its index at the end reads too.
    ///
    /// # Errors
    ///
    /// If FFmpeg cannot decode it, it holds no sound, or it is longer than [`MAX_FILM_MS`].
    pub fn audio(&self, bytes: std::sync::Arc<[u8]>) -> Result<Vec<i16>, FilmError> {
        let served = serve(bytes).map_err(|e| FilmError::Io(e.to_string()))?;
        let info = self.probe(served.url())?;
        if !info.has_audio {
            return Err(FilmError::NoAudio);
        }
        if info.duration_ms.is_some_and(|d| d > MAX_FILM_MS) {
            return Err(FilmError::TooLong);
        }
        self.sound(served.url())
    }

    /// The first sound stream of `url` as 48 kHz mono.
    fn sound(&self, url: &str) -> Result<Vec<i16>, FilmError> {
        let mut cmd = self.ffmpeg();
        Self::restrict_input(&mut cmd, url)?;
        // Cap decode duration at MAX_FILM_MS + 1s so containers with missing/forged duration
        // metadata cannot stream unbounded PCM into memory.
        let max_secs = (MAX_FILM_MS / 1000) + 1;
        cmd.args(["-i", url, "-t"])
            .arg(max_secs.to_string())
            .args(["-map", "0:a:0", "-vn", "-ac", "1", "-ar"])
            .arg(SAMPLE_RATE.to_string())
            .args(["-f", "s16le", "-"]);
        let max = ms_to_samples(MAX_FILM_MS);
        let max_bytes = (max + 2).saturating_mul(2);
        let bytes = run(cmd, max_bytes, SOUND_TIMEOUT)?;
        let samples: Vec<i16> = bytes
            .chunks_exact(2)
            .take(max + 1)
            .map(|b| i16::from_le_bytes([b[0], b[1]]))
            .collect();
        if samples.len() > max {
            return Err(FilmError::TooLong);
        }
        Ok(samples)
    }

    /// The first frame of the film at `url`, at most [`MAX_SIDE`] pixels on its longer side.
    ///
    /// # Errors
    ///
    /// If FFmpeg cannot decode the picture.
    pub fn poster(&self, url: &str) -> Result<VideoFrame, FilmError> {
        let mut cmd = self.ffmpeg();
        Self::restrict_input(&mut cmd, url)?;
        cmd.args(["-i", url, "-map", "0:v:0", "-an", "-frames:v", "1", "-vf"])
            .arg(filter(None))
            .args(["-f", "yuv4mpegpipe", "-"]);
        let out = run(cmd, MAX_POSTER_OUT, PROBE_TIMEOUT)?;
        let mut reader = y4m::Reader::new(out.as_slice())
            .map_err(|e| FilmError::Codec(format!("no picture: {e}")))?;
        reader
            .next_frame()
            .map_err(|e| FilmError::Io(e.to_string()))?
            .ok_or(FilmError::NoVideo)
    }

    /// FFmpeg writing the frames of `url` from `from_ms`, at `fps` frames a second at most,
    /// scaled to [`MAX_SIDE`]. The caller reads them from the child's stdout as YUV4MPEG.
    fn frames(&self, url: &str, from_ms: u64, fps: Option<f64>) -> std::io::Result<Child> {
        let mut cmd = self.ffmpeg();
        Self::restrict_input(&mut cmd, url)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e.to_string()))?;
        cmd.arg("-ss")
            .arg(format!("{}.{:03}", from_ms / 1000, from_ms % 1000))
            .args(["-i", url, "-map", "0:v:0", "-an", "-vf"])
            .arg(filter(fps))
            .args(["-f", "yuv4mpegpipe", "-"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        cmd.spawn().map(Child)
    }
}

/// A running FFmpeg, killed when dropped.
struct Child(std::process::Child);

impl Drop for Child {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The video filter: a steady frame rate (only for playing; the poster has one frame), the
/// size, and BT.601 limited range in 4:2:0, which [`crate::yuv_to_rgba`] reads.
fn filter(fps: Option<f64>) -> String {
    let side = MAX_SIDE;
    let scale = format!(
        "scale=w='min({side},iw)':h='min({side},ih)':force_original_aspect_ratio=decrease\
         :force_divisible_by=2:out_color_matrix=bt601:out_range=tv,format=yuv420p"
    );
    match fps {
        Some(fps) => format!("fps={},{scale}", fps_arg(fps)),
        None => scale,
    }
}

/// The steady rate a film plays at: its own up to [`MAX_FPS`], 25 when it gives none.
fn fps_arg(fps: f64) -> String {
    let fps = if fps.is_finite() && fps > 0.0 {
        fps.min(MAX_FPS)
    } else {
        25.0
    };
    format!("{fps:.3}")
}

fn ms_to_samples(ms: u64) -> usize {
    usize::try_from(ms * u64::from(SAMPLE_RATE) / 1000).unwrap_or(usize::MAX)
}

/// Replaces any loopback media URL (`http://127.0.0.1:<port>/<token>`) so the secret path never
/// leaks into error messages or logs.
fn redact_local_urls(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("http://127.0.0.1:") {
        out.push_str(&rest[..at]);
        out.push_str("[local-media]");
        let after = &rest[at + "http://127.0.0.1:".len()..];
        let end = after
            .find(|c: char| {
                !(c.is_ascii_alphanumeric() || matches!(c, '/' | ':' | '.' | '-' | '_'))
            })
            .unwrap_or(after.len());
        // Preserve trailing ':' that FFmpeg uses as a separator (`http://127.0.0.1:1234/tok: Invalid`).
        let trimmed = after[..end].trim_end_matches(':').len();
        rest = &after[trimmed..];
    }
    out.push_str(rest);
    out
}

/// Runs `cmd` to its end within `timeout` and at most `max_stdout` bytes, returning its stdout.
/// A failure carries its last line of stderr with loopback media URLs redacted.
fn run(
    mut cmd: Command,
    max_stdout: usize,
    timeout: std::time::Duration,
) -> Result<Vec<u8>, FilmError> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => FilmError::Missing,
        _ => FilmError::Io(e.to_string()),
    })?;
    // Read stdout and stderr on dedicated threads with byte caps so a stalling or oversized
    // FFmpeg output never blocks wait/timeout or exhausts memory.
    let mut stderr = child.stderr.take();
    let words = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(e) = stderr.as_mut() {
            let _ = e.take(MAX_STDERR as u64).read_to_end(&mut buf);
        }
        String::from_utf8_lossy(&buf).into_owned()
    });
    let mut stdout = child.stdout.take();
    let out_reader = std::thread::spawn(move || -> std::io::Result<(Vec<u8>, bool)> {
        let mut out = Vec::new();
        if let Some(s) = stdout.as_mut() {
            s.take(max_stdout as u64 + 1).read_to_end(&mut out)?;
        }
        let overflowed = out.len() > max_stdout;
        if overflowed {
            out.truncate(max_stdout);
        }
        Ok((out, overflowed))
    });
    let deadline = std::time::Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = out_reader.join();
                    let _ = words.join();
                    return Err(FilmError::Io("FFmpeg timed out".into()));
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(FilmError::Io(e.to_string()));
            }
        }
    };
    let (out, overflowed) = out_reader
        .join()
        .map_err(|_| FilmError::Io("FFmpeg stdout reader panicked".into()))?
        .map_err(|e| FilmError::Io(e.to_string()))?;
    let words = words.join().unwrap_or_default();
    if overflowed {
        return Err(FilmError::TooLong);
    }
    if status.success() {
        return Ok(out);
    }
    let last = words
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("it stopped without saying why")
        .trim();
    Err(FilmError::Codec(redact_local_urls(last)))
}

#[derive(serde::Deserialize)]
struct Probe {
    #[serde(default)]
    streams: Vec<ProbeStream>,
    #[serde(default)]
    format: Option<ProbeFormat>,
}

#[derive(serde::Deserialize)]
struct ProbeStream {
    #[serde(default)]
    codec_type: String,
    #[serde(default)]
    avg_frame_rate: Option<String>,
    #[serde(default)]
    r_frame_rate: Option<String>,
    #[serde(default)]
    width: Option<u32>,
    #[serde(default)]
    height: Option<u32>,
    /// Older ffprobes put the rotation here, as `rotate`.
    #[serde(default)]
    tags: Option<std::collections::HashMap<String, serde_json::Value>>,
    /// Newer ones put it in the display matrix side data, as `rotation`.
    #[serde(default)]
    side_data_list: Vec<std::collections::HashMap<String, serde_json::Value>>,
}

impl ProbeStream {
    /// Degrees the picture is turned when shown, from whichever place the ffprobe used.
    fn rotation(&self) -> i64 {
        let number = |v: &serde_json::Value| {
            v.as_i64()
                .or_else(|| v.as_f64().map(|f| f.round() as i64))
                .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
        };
        self.side_data_list
            .iter()
            .find_map(|d| d.get("rotation").and_then(number))
            .or_else(|| self.tags.as_ref()?.get("rotate").and_then(number))
            .unwrap_or(0)
    }

    /// Width and height as shown.
    fn shown_size(&self) -> Option<(u32, u32)> {
        let (w, h) = (
            self.width.filter(|w| *w > 0)?,
            self.height.filter(|h| *h > 0)?,
        );
        Some(if self.rotation().rem_euclid(180) == 90 {
            (h, w)
        } else {
            (w, h)
        })
    }
}

#[derive(serde::Deserialize)]
struct ProbeFormat {
    #[serde(default)]
    duration: Option<String>,
}

/// A rate as ffprobe writes it, `30000/1001`. `0/0` is no rate.
fn rate(s: &str) -> Option<f64> {
    let (n, d) = s.split_once('/').unwrap_or((s, "1"));
    let (n, d): (f64, f64) = (n.trim().parse().ok()?, d.trim().parse().ok()?);
    (n > 0.0 && d > 0.0).then(|| n / d)
}

fn parse_probe(json: &[u8]) -> Result<FilmInfo, FilmError> {
    let probe: Probe = serde_json::from_slice(json)
        .map_err(|e| FilmError::Io(format!("ffprobe wrote no readable answer: {e}")))?;
    let video = probe.streams.iter().find(|s| s.codec_type == "video");
    let fps = video.and_then(|v| {
        v.avg_frame_rate
            .as_deref()
            .and_then(rate)
            .or_else(|| v.r_frame_rate.as_deref().and_then(rate))
    });
    let duration_ms = probe
        .format
        .and_then(|f| f.duration)
        .and_then(|d| d.trim().parse::<f64>().ok())
        .filter(|d| d.is_finite() && *d >= 0.0)
        .map(|d| (d * 1000.0).round() as u64);
    Ok(FilmInfo {
        duration_ms,
        has_audio: probe.streams.iter().any(|s| s.codec_type == "audio"),
        has_video: video.is_some(),
        fps,
        size: video.and_then(ProbeStream::shown_size),
    })
}

/// Whether `input` starts with an RFC 3986 / FFmpeg protocol prefix (`scheme:...`, 2+ chars),
/// excluding single-letter Windows drive prefixes (`C:\...`) and absolute Unix paths.
fn has_protocol_prefix(input: &str) -> bool {
    let Some((scheme, _)) = input.split_once(':') else {
        return false;
    };
    scheme.len() >= 2
        && scheme.as_bytes()[0].is_ascii_alphabetic()
        && scheme
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_probe_answer_gives_length_streams_and_rate() {
        let json = br#"{
            "programs": [],
            "streams": [
                {"codec_type": "video", "avg_frame_rate": "30000/1001", "r_frame_rate": "30/1"},
                {"codec_type": "audio", "avg_frame_rate": "0/0", "r_frame_rate": "0/0"}
            ],
            "format": {"duration": "3.016000"}
        }"#;
        let info = parse_probe(json).unwrap();
        assert_eq!(info.duration_ms, Some(3016));
        assert!(info.has_audio && info.has_video);
        assert!((info.fps.unwrap() - 29.97).abs() < 0.01);
        assert_eq!(info.size, None);
    }

    #[test]
    fn a_turned_video_has_its_sides_swapped() {
        let new = br#"{"streams": [{"codec_type": "video", "width": 1920, "height": 1080,
            "side_data_list": [{"side_data_type": "Display Matrix", "rotation": -90}]}]}"#;
        assert_eq!(parse_probe(new).unwrap().size, Some((1080, 1920)));
        let old = br#"{"streams": [{"codec_type": "video", "width": 1920, "height": 1080,
            "tags": {"rotate": "270"}}]}"#;
        assert_eq!(parse_probe(old).unwrap().size, Some((1080, 1920)));
        let flipped = br#"{"streams": [{"codec_type": "video", "width": 640, "height": 360,
            "tags": {"rotate": "180"}}]}"#;
        assert_eq!(parse_probe(flipped).unwrap().size, Some((640, 360)));
    }

    #[test]
    fn a_probe_without_rate_or_length_says_so() {
        let json = br#"{"streams": [{"codec_type": "video", "avg_frame_rate": "0/0"}],
                        "format": {"duration": "N/A"}}"#;
        let info = parse_probe(json).unwrap();
        assert_eq!(info.duration_ms, None);
        assert_eq!(info.fps, None);
        assert!(!info.has_audio);
    }

    #[test]
    fn the_rate_is_capped_and_has_a_default() {
        assert_eq!(fps_arg(60.0), "30.000");
        assert_eq!(fps_arg(23.976), "23.976");
        assert_eq!(fps_arg(0.0), "25.000");
        assert_eq!(fps_arg(f64::NAN), "25.000");
    }

    #[test]
    fn local_media_tokens_are_redacted_and_remote_urls_refused() {
        assert_eq!(
            redact_local_urls("http://127.0.0.1:41234/deadbeef01234567: Invalid data"),
            "[local-media]: Invalid data"
        );
        let check = |url: &str| Ffmpeg::restrict_input(&mut Command::new("ffmpeg"), url);
        assert!(check("http://127.0.0.1:1234/abcd").is_ok());
        assert!(check("file:/tmp/clip 12:34.mp4").is_ok());
        assert!(check("/tmp/clip 12:34.mp4").is_ok());
        assert!(check(r"C:\Users\alice\video.mp4").is_ok());
        assert!(check("https://evil.example/video.mp4").is_err());
        assert!(check("http://169.254.169.254/latest/meta-data").is_err());
        assert!(check("concat:/etc/passwd").is_err());
    }
}
