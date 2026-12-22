//! Audio files to PCM: MP3, FLAC, WAV, Ogg/Vorbis and Ogg/Opus, plus AAC/M4A with the
//! `patented-codecs` feature. Without it an M4A is [`DecodeError::Unsupported`].
//!
//! Symphonia reads every container and every codec but Opus. Ogg/Opus packets go to
//! opus-rs, a pure-Rust Opus decoder. Either way the result is the crate's one format:
//! 48 kHz mono signed 16 bit. Decoding a whole clip takes a while for long files, so callers
//! run [`decode`] off the UI thread.
//!
//! [`duration_ms`] reads only the length, from the container: the last granule position of
//! an Ogg stream, or the frame count symphonia reads from the header of the other formats.
//! It decodes nothing.

use std::io::{Cursor, Read, Seek, SeekFrom};

use symphonia::core::codecs::audio::well_known::CODEC_ID_OPUS;
use symphonia::core::codecs::audio::{
    AudioCodecParameters, AudioDecoderOptions, CODEC_ID_NULL_AUDIO,
};
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, Track};
use symphonia::core::io::{MediaSource, MediaSourceStream};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::packet::Packet;
use symphonia::core::units::Duration as Frames;

use crate::SAMPLE_RATE;

/// The longest Opus frame: 120 ms at 48 kHz.
const OPUS_MAX_FRAME: usize = 5760;
/// Maximum decoded output samples: 30 minutes at 48 kHz (matching `film::MAX_FILM_MS`).
const MAX_DECODED_SAMPLES: usize = 30 * 60 * SAMPLE_RATE as usize;
/// Sane audio sample rate bounds to prevent decompression/resampling memory amplification
/// (e.g., a crafted WAV header claiming `sample_rate = 1 Hz`).
const MIN_SAMPLE_RATE: u32 = 8_000;
const MAX_SAMPLE_RATE: u32 = 384_000;

/// Why a file did not decode.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum DecodeError {
    /// The container or the codec is not one this crate reads.
    #[error("unsupported audio format: {0}")]
    Unsupported(String),
    /// The file is damaged.
    #[error("the audio could not be decoded: {0}")]
    Corrupt(String),
    /// The file holds no audio.
    #[error("the file holds no audio")]
    Empty,
}

/// A decoded clip: 48 kHz mono samples.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Pcm {
    pub samples: Vec<i16>,
}

impl Pcm {
    /// Length in milliseconds.
    #[must_use]
    pub fn duration_ms(&self) -> u64 {
        self.samples.len() as u64 * 1000 / u64::from(SAMPLE_RATE)
    }
}

/// Whether `mime` names an Ogg file but `bytes` do not start like one. Encrypted media or
/// a wrong file is then turned away before symphonia's probe scans it for other formats.
fn not_the_ogg_it_claims(bytes: &[u8], mime: Option<&str>) -> bool {
    mime.is_some_and(|m| m.starts_with("audio/ogg")) && !bytes.starts_with(b"OggS")
}

/// Decodes a whole audio file. `mime` is a hint: the content decides, except that a file
/// labelled Ogg must be Ogg.
///
/// Symphonia's readers can panic on damaged input (the AAC ADTS reader overflowed on noise
/// it took for a frame). A panic inside the decode is caught and counts as a damaged file,
/// so a bad attachment never takes the app down.
///
/// # Errors
///
/// When the format is not supported, the file is damaged or it holds no audio.
pub fn decode(bytes: Vec<u8>, mime: Option<&str>) -> Result<Pcm, DecodeError> {
    if not_the_ogg_it_claims(&bytes, mime) {
        return Err(DecodeError::Unsupported("not an Ogg file".to_owned()));
    }
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        decode_unguarded(bytes, mime)
    }))
    .unwrap_or_else(|_| Err(DecodeError::Corrupt("the decoder panicked".to_owned())))
}

fn decode_unguarded(bytes: Vec<u8>, mime: Option<&str>) -> Result<Pcm, DecodeError> {
    let stream = MediaSourceStream::new(Box::new(Cursor::new(bytes)), Default::default());
    let mut hint = Hint::new();
    if let Some(mime) = mime {
        hint.mime_type(mime);
    }
    let mut format = symphonia::default::get_probe()
        .probe(
            &hint,
            stream,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|e| DecodeError::Unsupported(e.to_string()))?;
    let track = format
        .tracks()
        .iter()
        .find(|t| audio_params(t).is_some())
        .ok_or(DecodeError::Empty)?;
    let id = track.id;
    let delay = track.delay;
    let params = audio_params(track).ok_or(DecodeError::Empty)?.clone();
    let (mono, rate) = if params.codec == CODEC_ID_OPUS {
        (decode_opus(format.as_mut(), id, delay)?, SAMPLE_RATE)
    } else {
        decode_symphonia(format.as_mut(), id, &params)?
    };
    if mono.is_empty() {
        return Err(DecodeError::Empty);
    }
    if !(MIN_SAMPLE_RATE..=MAX_SAMPLE_RATE).contains(&rate) {
        return Err(DecodeError::Corrupt(format!(
            "unsupported sample rate {rate} Hz"
        )));
    }
    let out_len = u64::try_from(mono.len())
        .ok()
        .and_then(|n| n.checked_mul(u64::from(SAMPLE_RATE)))
        .map(|n| n / u64::from(rate))
        .and_then(|n| usize::try_from(n).ok())
        .ok_or_else(|| DecodeError::Corrupt("audio length overflow".to_owned()))?;
    if out_len > MAX_DECODED_SAMPLES {
        return Err(DecodeError::Corrupt("audio clip is too long".to_owned()));
    }
    let samples = resample(&mono, rate, SAMPLE_RATE)
        .into_iter()
        .map(|x| (x.clamp(-1.0, 1.0) * 32767.0) as i16)
        .collect();
    Ok(Pcm { samples })
}

/// The length of an audio file in milliseconds, read from its container without decoding.
/// `None` when the container does not say (an MP3 without a Xing header, an M4A) or the file
/// is not audio this crate reads. `mime` is a hint: the content decides, except that a file
/// labelled Ogg must be Ogg. A panic inside symphonia counts as "does not say", as in
/// [`decode`].
pub fn duration_ms<R>(mut src: R, mime: Option<&str>) -> Option<u64>
where
    R: Read + Seek + Send + Sync + 'static,
{
    let mut magic = [0u8; 4];
    let ogg = src.read_exact(&mut magic).is_ok() && magic == *b"OggS";
    src.seek(SeekFrom::Start(0)).ok()?;
    if !ogg && not_the_ogg_it_claims(&[], mime) {
        return None;
    }
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        duration_unguarded(src, ogg, mime)
    }))
    .ok()
    .flatten()
}

fn duration_unguarded<R>(mut src: R, ogg: bool, mime: Option<&str>) -> Option<u64>
where
    R: Read + Seek + Send + Sync + 'static,
{
    if ogg && let Some(ms) = ogg_duration_ms(&mut src) {
        return Some(ms);
    }
    src.seek(SeekFrom::Start(0)).ok()?;
    let stream = MediaSourceStream::new(Box::new(Seekable(src)), Default::default());
    let mut hint = Hint::new();
    if let Some(mime) = mime {
        hint.mime_type(mime);
    }
    let format = symphonia::default::get_probe()
        .probe(
            &hint,
            stream,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .ok()?;
    let track = format.tracks().iter().find(|t| audio_params(t).is_some())?;
    let frames = track.num_frames?;
    if let Some(base) = track.time_base {
        let t = base.calc_duration(Frames::new(frames))?;
        return u64::try_from(t.as_millis()).ok();
    }
    let rate = u64::from(audio_params(track)?.sample_rate?);
    (rate > 0).then(|| frames * 1000 / rate)
}

/// Any seekable reader as a symphonia source. The length is unknown to symphonia, which only
/// costs it the end-of-file shortcut.
struct Seekable<R>(R);

impl<R: Read> Read for Seekable<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.0.read(buf)
    }
}

impl<R: Seek> Seek for Seekable<R> {
    fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
        self.0.seek(pos)
    }
}

impl<R: Read + Seek + Send + Sync> MediaSource for Seekable<R> {
    fn is_seekable(&self) -> bool {
        true
    }
    fn byte_len(&self) -> Option<u64> {
        None
    }
}

/// The biggest Ogg page: a 27 byte header, 255 lacing values and 255 full segments.
const OGG_MAX_PAGE: u64 = 27 + 255 + 255 * 255;

/// The length of an Ogg/Opus or Ogg/Vorbis stream: the granule position of its last page,
/// less the Opus pre-skip, over the sample rate the first page names.
fn ogg_duration_ms(src: &mut (impl Read + Seek)) -> Option<u64> {
    // The first page holds the identification header.
    let mut first = vec![0u8; 27 + 255 + 64];
    let n = read_up_to(src, &mut first)?;
    let first = &first[..n];
    if first.len() < 28 || &first[..4] != b"OggS" {
        return None;
    }
    let serial = &first[14..18];
    let head = 27 + usize::from(first[26]);
    let packet = first.get(head..)?;
    let (rate, skip) = if packet.starts_with(b"OpusHead") && packet.len() >= 12 {
        // RFC 7845: the granule runs at 48 kHz; the pre-skip is not audio.
        (
            48_000u64,
            u64::from(u16::from_le_bytes([packet[10], packet[11]])),
        )
    } else if packet.starts_with(b"\x01vorbis") && packet.len() >= 16 {
        let rate = u32::from_le_bytes(packet[12..16].try_into().ok()?);
        (u64::from(rate), 0)
    } else {
        return None;
    };
    // The last page of the stream sits in the file's tail.
    let len = src.seek(SeekFrom::End(0)).ok()?;
    let from = len.saturating_sub(OGG_MAX_PAGE * 2);
    src.seek(SeekFrom::Start(from)).ok()?;
    let mut tail = Vec::with_capacity((len - from) as usize);
    src.take(len - from).read_to_end(&mut tail).ok()?;
    let granule = (0..tail.len().saturating_sub(26))
        .rev()
        .filter(|&i| &tail[i..i + 4] == b"OggS" && &tail[i + 14..i + 18] == serial)
        .map(|i| u64::from_le_bytes(tail[i + 6..i + 14].try_into().unwrap_or_default()))
        // -1: no packet ends on that page.
        .find(|g| *g != u64::MAX)?;
    (rate > 0).then(|| granule.saturating_sub(skip) * 1000 / rate)
}

/// Reads until `buf` is full or the source ends. Returns how much it read.
fn read_up_to(src: &mut impl Read, buf: &mut [u8]) -> Option<usize> {
    let mut at = 0;
    while at < buf.len() {
        match src.read(&mut buf[at..]) {
            Ok(0) => break,
            Ok(n) => at += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
    Some(at)
}

/// The audio codec parameters of `track`, or `None` when it is not an audio track.
fn audio_params(track: &Track) -> Option<&AudioCodecParameters> {
    track
        .codec_params
        .as_ref()?
        .audio()
        .filter(|a| a.codec != CODEC_ID_NULL_AUDIO)
}

/// Reads packets of track `id` until the end of the file. `None` at the end.
fn next_packet(format: &mut dyn FormatReader, id: u32) -> Result<Option<Packet>, DecodeError> {
    loop {
        match format.next_packet() {
            Ok(Some(p)) if p.track_id == id => return Ok(Some(p)),
            Ok(Some(_)) => {}
            Ok(None) => return Ok(None),
            Err(SymError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                return Ok(None);
            }
            Err(SymError::ResetRequired) => return Ok(None),
            Err(e) => return Err(DecodeError::Corrupt(e.to_string())),
        }
    }
}

fn decode_symphonia(
    format: &mut dyn FormatReader,
    id: u32,
    params: &AudioCodecParameters,
) -> Result<(Vec<f32>, u32), DecodeError> {
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default())
        .map_err(|e| DecodeError::Unsupported(e.to_string()))?;
    let mut mono = Vec::new();
    let mut rate = params.sample_rate.unwrap_or(SAMPLE_RATE);
    let mut interleaved: Vec<f32> = Vec::new();
    while let Some(packet) = next_packet(format, id)? {
        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            // One bad packet is skipped, as players do.
            Err(SymError::DecodeError(e)) => {
                tracing::debug!("skipping an audio packet: {e}");
                continue;
            }
            Err(e) => return Err(DecodeError::Corrupt(e.to_string())),
        };
        let spec = decoded.spec();
        rate = spec.rate();
        if !(MIN_SAMPLE_RATE..=MAX_SAMPLE_RATE).contains(&rate) {
            return Err(DecodeError::Corrupt(format!(
                "unsupported sample rate {rate} Hz"
            )));
        }
        let channels = spec.channels().count().max(1);
        decoded.copy_to_vec_interleaved(&mut interleaved);
        downmix(&interleaved, channels, &mut mono);
        // Limit decoded samples proportionally to the source rate so we never exceed
        // MAX_DECODED_SAMPLES after resampling.
        let max_input = (MAX_DECODED_SAMPLES as u64 * u64::from(rate) / u64::from(SAMPLE_RATE))
            as usize
            + rate as usize;
        if mono.len() > max_input {
            return Err(DecodeError::Corrupt("audio clip is too long".to_owned()));
        }
    }
    Ok((mono, rate))
}

fn decode_opus(
    format: &mut dyn FormatReader,
    id: u32,
    delay: Option<u32>,
) -> Result<Vec<f32>, DecodeError> {
    // A mono decoder downmixes stereo packets itself.
    let mut decoder = opus_rs::OpusDecoder::new(SAMPLE_RATE as i32, 1)
        .map_err(|e| DecodeError::Unsupported(e.to_owned()))?;
    let mut frame = vec![0.0f32; OPUS_MAX_FRAME];
    let mut mono = Vec::new();
    let skip = delay.unwrap_or(0) as usize;
    let max_raw = MAX_DECODED_SAMPLES.saturating_add(skip);
    while let Some(packet) = next_packet(format, id)? {
        match decoder.decode(&packet.data, OPUS_MAX_FRAME, &mut frame) {
            Ok(n) => {
                mono.extend_from_slice(&frame[..n.min(OPUS_MAX_FRAME)]);
                if mono.len() > max_raw {
                    return Err(DecodeError::Corrupt("audio clip is too long".to_owned()));
                }
            }
            Err(e) => tracing::debug!("skipping an Opus packet: {e}"),
        }
    }
    // The encoder's lookahead, which the stream says to drop.
    mono.drain(..skip.min(mono.len()));
    Ok(mono)
}

fn downmix(interleaved: &[f32], channels: usize, out: &mut Vec<f32>) {
    out.extend(
        interleaved
            .chunks(channels)
            .map(|c| c.iter().sum::<f32>() / channels as f32),
    );
}

/// Linear resampling: fine for speech and music clips on a chat timeline.
fn resample(input: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || from == 0 {
        return input.to_vec();
    }
    let len = (input.len() as u64 * u64::from(to) / u64::from(from)) as usize;
    let step = f64::from(from) / f64::from(to);
    (0..len)
        .map(|i| {
            let pos = i as f64 * step;
            let at = pos as usize;
            let frac = (pos - at as f64) as f32;
            let a = input[at.min(input.len() - 1)];
            let b = input[(at + 1).min(input.len() - 1)];
            a + (b - a) * frac
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::goertzel_ratio;

    /// Decodes a fixture and checks it is about 0.3 s of a 440 Hz tone.
    fn tone(bytes: &[u8], mime: &str) {
        let pcm = decode(bytes.to_vec(), Some(mime)).unwrap_or_else(|e| panic!("{mime}: {e}"));
        let ms = pcm.duration_ms();
        assert!((250..=400).contains(&ms), "{mime}: {ms} ms");
        let middle = &pcm.samples[4800..9600];
        let ratio = goertzel_ratio(middle, 440.0, SAMPLE_RATE);
        assert!(ratio > 0.5, "{mime}: 440 Hz carries {ratio}");
    }

    #[test]
    fn wav_decodes() {
        tone(include_bytes!("../fixtures/tone.wav"), "audio/wav");
    }

    #[test]
    fn mp3_decodes() {
        tone(include_bytes!("../fixtures/tone.mp3"), "audio/mpeg");
    }

    #[cfg(feature = "patented-codecs")]
    #[test]
    fn aac_in_m4a_decodes() {
        tone(include_bytes!("../fixtures/tone.m4a"), "audio/mp4");
    }

    #[cfg(not(feature = "patented-codecs"))]
    #[test]
    fn aac_in_m4a_is_unsupported_without_the_feature() {
        let e = decode(
            include_bytes!("../fixtures/tone.m4a").to_vec(),
            Some("audio/mp4"),
        );
        assert!(matches!(e, Err(DecodeError::Unsupported(_))), "{e:?}");
    }

    #[test]
    fn flac_decodes() {
        tone(include_bytes!("../fixtures/tone.flac"), "audio/flac");
    }

    #[test]
    fn ogg_vorbis_decodes() {
        tone(include_bytes!("../fixtures/tone.ogg"), "audio/ogg");
    }

    #[test]
    fn ogg_opus_decodes() {
        tone(include_bytes!("../fixtures/tone.opus"), "audio/ogg");
    }

    #[test]
    fn the_content_decides_not_the_mime() {
        tone(include_bytes!("../fixtures/tone.opus"), "audio/mpeg");
    }

    #[test]
    fn garbage_is_an_error() {
        let e = decode(b"not audio at all, just words".to_vec(), Some("audio/ogg"));
        assert!(matches!(e, Err(DecodeError::Unsupported(_))), "{e:?}");
    }

    /// The length from the container alone, against the decoded length.
    fn same_length(bytes: &'static [u8], mime: &str) {
        let probed = duration_ms(Cursor::new(bytes), Some(mime))
            .unwrap_or_else(|| panic!("{mime}: no length in the container"));
        let decoded = decode(bytes.to_vec(), Some(mime)).unwrap().duration_ms();
        assert!(
            probed.abs_diff(decoded) <= 30,
            "{mime}: {probed} vs {decoded}"
        );
    }

    #[test]
    fn the_length_comes_from_the_container() {
        same_length(include_bytes!("../fixtures/tone.wav"), "audio/wav");
        same_length(include_bytes!("../fixtures/tone.flac"), "audio/flac");
        same_length(include_bytes!("../fixtures/tone.ogg"), "audio/ogg");
        same_length(include_bytes!("../fixtures/tone.opus"), "audio/ogg");
        // symphonia's MP4 reader leaves the frame count out, and without patented-codecs
        // there is no MP4 reader: an M4A has no length here either way.
        assert_eq!(
            duration_ms(
                Cursor::new(include_bytes!("../fixtures/tone.m4a")),
                Some("audio/mp4")
            ),
            None
        );
    }

    #[test]
    fn a_long_recording_has_its_length_without_decoding() {
        let pcm = vec![0i16; SAMPLE_RATE as usize * 12 + 4800];
        let ogg = crate::encode_ogg_opus(&pcm).unwrap();
        assert_eq!(
            duration_ms(Cursor::new(ogg), Some("audio/ogg")),
            Some(12_100)
        );
        assert_eq!(duration_ms(Cursor::new(b"no audio".to_vec()), None), None);
    }

    #[test]
    fn resampling_scales_the_length() {
        assert_eq!(resample(&[0.0; 441], 44_100, 48_000).len(), 480);
        assert_eq!(resample(&[0.5; 10], 48_000, 48_000), vec![0.5; 10]);
    }
}

#[cfg(test)]
mod noise_tests {
    /// Encrypted media is noise, and symphonia's AAC ADTS reader once panicked on a sync word
    /// it found in noise (seen once in an integration test, not reproduced with these bytes).
    /// Noise never panics, and a file labelled Ogg that is not Ogg never reaches the probe.
    #[test]
    fn noise_never_panics_the_probe() {
        let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
        for len in (64..4096).step_by(61) {
            let bytes: Vec<u8> = (0..len)
                .map(|_| {
                    x ^= x << 13;
                    x ^= x >> 7;
                    x ^= x << 17;
                    (x >> 24) as u8
                })
                .collect();
            // An ADTS sync word near the end, where the reader reads past the data.
            for back in 2..12 {
                let mut planted = bytes.clone();
                planted[len - back] = 0xFF;
                planted[len - back + 1] = 0xF1;
                let _ = super::decode(planted.clone(), None);
                let _ = super::duration_ms(std::io::Cursor::new(planted), None);
            }
            if !bytes.starts_with(b"OggS") {
                assert!(matches!(
                    super::decode(bytes.clone(), Some("audio/ogg")),
                    Err(super::DecodeError::Unsupported(_))
                ));
                assert_eq!(
                    super::duration_ms(std::io::Cursor::new(bytes.clone()), Some("audio/ogg")),
                    None
                );
            }
            for mime in [Some("audio/ogg"), None] {
                let _ = super::decode(bytes.clone(), mime);
                let _ = super::duration_ms(std::io::Cursor::new(bytes.clone()), mime);
            }
        }
    }

    #[test]
    fn absurd_low_sample_rate_wav_is_rejected_without_oom() {
        // Minimal 1-channel 16-bit PCM WAV header claiming 1 Hz sample rate and 1000 samples
        // (which would expand to 48,000,000 samples if resampled to 48 kHz unchecked).
        let data_len: u32 = 2000;
        let mut wav = Vec::with_capacity(44 + data_len as usize);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_len).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes()); // PCM fmt chunk size
        wav.extend_from_slice(&1u16.to_le_bytes()); // PCM format
        wav.extend_from_slice(&1u16.to_le_bytes()); // 1 channel
        wav.extend_from_slice(&1u32.to_le_bytes()); // 1 Hz sample rate
        wav.extend_from_slice(&2u32.to_le_bytes()); // byte rate
        wav.extend_from_slice(&2u16.to_le_bytes()); // block align
        wav.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_len.to_le_bytes());
        wav.resize(44 + data_len as usize, 0);

        let err = super::decode(wav, Some("audio/wav")).unwrap_err();
        assert!(matches!(err, super::DecodeError::Corrupt(_)), "{err:?}");
    }
}
