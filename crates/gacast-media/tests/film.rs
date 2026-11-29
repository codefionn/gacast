//! Video files through the system's FFmpeg: the loopback server, the probe, the sound, the
//! poster and the projector that follows the sound's clock.
//!
//! The films are made by the same FFmpeg at test time, with codecs every build has (MPEG-4
//! Part 2 and AAC in MP4, the index at the end). Without FFmpeg the tests say so and pass,
//! except under CI, which installs it.

use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gacast_media::film::{Ffmpeg, FilmError, MAX_SIDE, Projector, plain, serve};
use gacast_media::{FrameSlot, Playback, RecordingSink, SAMPLE_RATE};

fn ffmpeg() -> Option<Ffmpeg> {
    let found = Ffmpeg::find(plain);
    if found.is_none() {
        assert!(
            std::env::var_os("CI").is_none(),
            "CI must have ffmpeg and ffprobe on PATH"
        );
        eprintln!("no ffmpeg on PATH, skipping");
    }
    found
}

/// A film of one second red then one second blue, `w` by `h`, with a 440 Hz tone when
/// `sound`.
fn film(ffmpeg: &Ffmpeg, w: u32, h: u32, sound: bool) -> Arc<[u8]> {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("film.mp4");
    let size = format!("{w}x{h}");
    let mut cmd = Command::new(ffmpeg.path());
    cmd.args(["-v", "error", "-nostdin", "-f", "lavfi", "-i"])
        .arg(format!("color=c=red:s={size}:r=25:d=1"))
        .args(["-f", "lavfi", "-i"])
        .arg(format!("color=c=blue:s={size}:r=25:d=1"));
    if sound {
        cmd.args(["-f", "lavfi", "-i", "sine=frequency=440:duration=2"]);
    }
    cmd.args([
        "-filter_complex",
        "[0:v][1:v]concat=n=2:v=1:a=0[v]",
        "-map",
        "[v]",
    ]);
    if sound {
        cmd.args(["-map", "2:a", "-c:a", "aac"]);
    }
    cmd.args(["-c:v", "mpeg4", "-q:v", "2"]).arg(&out);
    let status = cmd.status().unwrap();
    assert!(status.success(), "ffmpeg did not make the test film");
    std::fs::read(Path::new(&out)).unwrap().into()
}

fn reddish(px: [u8; 4]) -> bool {
    px[0] > 200 && px[1] < 60 && px[2] < 60
}

fn bluish(px: [u8; 4]) -> bool {
    px[2] > 200 && px[0] < 60 && px[1] < 60
}

#[test]
fn a_film_with_its_index_at_the_end_plays_from_the_server() {
    let Some(ffmpeg) = ffmpeg() else { return };
    let bytes = film(&ffmpeg, 320, 180, true);
    // The index of an MP4 that FFmpeg writes to a file comes after the frames: a pipe could
    // not read it.
    let moov = bytes.windows(4).position(|w| w == b"moov").unwrap();
    let mdat = bytes.windows(4).position(|w| w == b"mdat").unwrap();
    assert!(moov > mdat);

    let served = serve(bytes).unwrap();
    let info = ffmpeg.probe(served.url()).unwrap();
    assert!(info.has_audio && info.has_video);
    assert!(
        info.duration_ms.is_some_and(|d| (1900..2200).contains(&d)),
        "{info:?}"
    );
    assert!(info.fps.is_some_and(|f| (f - 25.0).abs() < 0.1), "{info:?}");

    let sound = ffmpeg.soundtrack(served.url(), &info).unwrap();
    let ms = sound.len() as u64 * 1000 / u64::from(SAMPLE_RATE);
    assert!((1900..2200).contains(&ms), "{ms} ms");
    let sink = RecordingSink::new();
    let playback = Playback::start(sound.into(), 0, Box::new(sink.clone()), |_| {});
    std::thread::sleep(Duration::from_millis(300));
    drop(playback);
    assert!(sink.hears(440.0));

    let poster = ffmpeg.poster(served.url()).unwrap();
    assert_eq!((poster.width, poster.height), (320, 180));
    assert!(
        reddish(poster.pixel(160, 90)),
        "{:?}",
        poster.pixel(160, 90)
    );
}

#[test]
fn a_proxy_in_the_environment_is_not_asked() {
    let Some(ffmpeg) = ffmpeg() else { return };
    let served = serve(film(&ffmpeg, 64, 64, false)).unwrap();
    // A spawn hook that sets a proxy nobody listens on. FFmpeg would fail through it, and it
    // would see the secret path; the crate's commands drop it.
    fn with_proxy(program: &Path) -> Command {
        let mut cmd = Command::new(program);
        cmd.env("http_proxy", "http://127.0.0.1:9")
            .env("HTTP_PROXY", "http://127.0.0.1:9");
        cmd
    }
    let proxied = Ffmpeg::find(with_proxy).unwrap();
    assert!(proxied.probe(served.url()).is_ok());
    assert!(proxied.poster(served.url()).is_ok());
}

#[test]
fn a_silent_film_gets_silence_of_its_length() {
    let Some(ffmpeg) = ffmpeg() else { return };
    let served = serve(film(&ffmpeg, 64, 64, false)).unwrap();
    let info = ffmpeg.probe(served.url()).unwrap();
    assert!(!info.has_audio);
    let sound = ffmpeg.soundtrack(served.url(), &info).unwrap();
    let ms = sound.len() as u64 * 1000 / u64::from(SAMPLE_RATE);
    assert!((1900..2200).contains(&ms), "{ms} ms");
    assert!(sound.iter().all(|s| *s == 0));
}

#[test]
fn a_large_film_is_scaled_down_and_keeps_its_shape() {
    let Some(ffmpeg) = ffmpeg() else { return };
    let served = serve(film(&ffmpeg, 1280, 720, false)).unwrap();
    let poster = ffmpeg.poster(served.url()).unwrap();
    assert_eq!(poster.width, MAX_SIDE);
    // Rounded to an even height for 4:2:0.
    assert_eq!(poster.height, (MAX_SIDE * 720 / 1280).next_multiple_of(2));
}

#[test]
fn a_file_that_is_no_film_says_why() {
    let Some(ffmpeg) = ffmpeg() else { return };
    let served = serve(Arc::from(&b"not a film at all"[..])).unwrap();
    let err = ffmpeg.poster(served.url()).unwrap_err();
    assert!(matches!(err, FilmError::Codec(_)), "{err:?}");
}

/// Waits until `pick` holds for the newest frame in `slot`. Panics after five seconds.
fn until(slot: &FrameSlot, pick: impl Fn([u8; 4]) -> bool) {
    let start = Instant::now();
    loop {
        if let Some(f) = slot.latest()
            && pick(f.pixel(f.width / 2, f.height / 2))
        {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "the picture did not change"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn the_projector_follows_the_clock_and_its_seeks() {
    let Some(ffmpeg) = ffmpeg() else { return };
    let served = serve(film(&ffmpeg, 160, 90, true)).unwrap();
    let info = ffmpeg.probe(served.url()).unwrap();
    let sound = ffmpeg.soundtrack(served.url(), &info).unwrap();
    let playback = Playback::start(sound.into(), 0, Box::new(RecordingSink::new()), |_| {});
    playback.pause();
    let slot = FrameSlot::new();
    let _projector = Projector::start(
        ffmpeg.clone(),
        served.url().to_owned(),
        info.fps,
        playback.clock(),
        slot.clone(),
        None,
    );
    // Held at the start: the first frame shows.
    until(&slot, reddish);
    // A seek while held shows the frame there.
    playback.seek(1500);
    until(&slot, bluish);
    // Back to the start, then playing on through the cut.
    playback.seek(0);
    until(&slot, reddish);
    let before = slot.revision();
    playback.resume();
    until(&slot, bluish);
    // At 1.5 s of film there are frames to spare: a slow runner (macOS CI) decodes behind the
    // clock and the projector skips to keep up, so only a few have to show on the way.
    assert!(
        slot.revision() > before + 3,
        "frames should follow each other"
    );
}

#[test]
fn the_projector_leaves_the_resting_picture_when_the_sound_ends() {
    let Some(ffmpeg) = ffmpeg() else { return };
    let served = serve(film(&ffmpeg, 160, 90, false)).unwrap();
    let info = ffmpeg.probe(served.url()).unwrap();
    let poster = ffmpeg.poster(served.url()).unwrap();
    let sound = ffmpeg.soundtrack(served.url(), &info).unwrap();
    let playback = Playback::start(sound.into(), 1500, Box::new(RecordingSink::new()), |_| {});
    let slot = FrameSlot::new();
    let _projector = Projector::start(
        ffmpeg.clone(),
        served.url().to_owned(),
        info.fps,
        playback.clock(),
        slot.clone(),
        Some(poster),
    );
    until(&slot, bluish);
    // Played to the end: the first frame, red, is back.
    until(&slot, reddish);
    assert!(playback.is_finished());
}

/// 0.3 s of a 440 Hz tone, AAC in M4A with its index at the end (`fixtures/make.sh`).
const TONE_M4A: &[u8] = include_bytes!("../fixtures/tone.m4a");

#[test]
fn an_aac_clip_decodes_through_ffmpeg() {
    let Some(ffmpeg) = ffmpeg() else { return };
    let samples = ffmpeg.audio(Arc::from(TONE_M4A)).unwrap();
    let ms = samples.len() as u64 * 1000 / u64::from(SAMPLE_RATE);
    assert!((250..=400).contains(&ms), "{ms} ms");
    let sink = RecordingSink::new();
    let playback = Playback::start(samples.into(), 0, Box::new(sink.clone()), |_| {});
    std::thread::sleep(Duration::from_millis(200));
    drop(playback);
    assert!(sink.hears(440.0));
}

#[test]
fn a_film_without_sound_is_no_audio_clip() {
    let Some(ffmpeg) = ffmpeg() else { return };
    let err = ffmpeg.audio(film(&ffmpeg, 64, 64, false)).unwrap_err();
    assert_eq!(err, FilmError::NoAudio);
}

#[test]
fn the_probe_reads_the_size_a_film_shows_at() {
    let Some(ffmpeg) = ffmpeg() else { return };
    let served = serve(film(&ffmpeg, 320, 180, false)).unwrap();
    assert_eq!(ffmpeg.probe(served.url()).unwrap().size, Some((320, 180)));
}

#[test]
fn ffmpeg_rejects_hls_playlists_and_non_loopback_urls() {
    let Some(ffmpeg) = ffmpeg() else { return };
    assert!(ffmpeg.probe("https://example.invalid/video.mp4").is_err());
    let playlist = b"#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:10\n#EXTINF:10.0,\nfile:///etc/passwd\n#EXT-X-ENDLIST\n";
    let served = serve(Arc::from(&playlist[..])).unwrap();
    assert!(ffmpeg.probe(served.url()).is_err());
}
