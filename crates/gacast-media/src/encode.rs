//! Encodes a recording into an Ogg/Opus file (RFC 7845) for a voice message.
//!
//! The Opus packets come from opus-rs, the same pure-Rust port of libopus that
//! [`crate::decode`] uses to play clips, so no C library is built. There is no mature Ogg
//! writer crate, and the container is small: an `OpusHead` page, an `OpusTags` page, then
//! audio pages of 20 ms packets with the page CRC from RFC 3533. That part is written here,
//! including packets that run on over a page boundary.
//!
//! The input is this crate's format (48 kHz mono i16). The waveform for MSC1767 is computed
//! by [`waveform`], which does not depend on the encoder.

use crate::SAMPLE_RATE;

/// Samples in one 20 ms Opus packet at 48 kHz.
const PACKET_SAMPLES: usize = 960;
/// Packets per Ogg page: one second of audio. Big packets end a page sooner, since a page
/// holds at most 255 lacing segments.
const PACKETS_PER_PAGE: usize = 50;
/// Bitrate for speech. Element and other clients send voice at 24 to 32 kb/s.
const BITRATE: i32 = 32_000;
/// The biggest packet libopus recommends to allocate for.
const MAX_PACKET: usize = 4000;
/// The MSC1767 waveform scale: values run from 0 to this.
pub const WAVEFORM_MAX: u16 = 1024;
/// How many values [`waveform`] returns at most.
pub const WAVEFORM_POINTS: usize = 100;

/// Errors from [`encode_ogg_opus`].
#[derive(Debug, thiserror::Error)]
pub enum EncodeError {
    #[error("there is no audio to encode")]
    Empty,
    #[error("opus: {0}")]
    Opus(&'static str),
}

/// Encodes 48 kHz mono samples into an Ogg/Opus file.
///
/// # Errors
///
/// When `samples` is empty or the Opus encoder fails.
pub fn encode_ogg_opus(samples: &[i16]) -> Result<Vec<u8>, EncodeError> {
    if samples.is_empty() {
        return Err(EncodeError::Empty);
    }
    let mut encoder = opus_rs::OpusEncoder::new(SAMPLE_RATE as i32, 1, opus_rs::Application::Voip)
        .map_err(EncodeError::Opus)?;
    encoder.bitrate_bps = BITRATE;
    let pre_skip = encoder.lookahead();

    let serial = 0x6761_6361; // "gaca": any value works for a single stream.
    let mut ogg = OggWriter::new(serial);
    ogg.header_page(FLAG_BOS, &opus_head(pre_skip as u16));
    ogg.header_page(0, &opus_tags());

    // Pad the end so the last packet is whole and the lookahead is flushed out.
    let total = samples.len();
    let padded = (total + pre_skip).div_ceil(PACKET_SAMPLES) * PACKET_SAMPLES;
    let mut pcm = samples.to_vec();
    pcm.resize(padded, 0);

    let mut buf = vec![0u8; MAX_PACKET];
    let chunks = pcm.chunks(PACKET_SAMPLES).count();
    for (i, chunk) in pcm.chunks(PACKET_SAMPLES).enumerate() {
        let n = encoder
            .encode_i16(chunk, PACKET_SAMPLES, &mut buf)
            .map_err(EncodeError::Opus)?;
        // The granule position counts output samples including the pre-skip; the last
        // packet's tells the decoder where the real audio ends.
        let last = i + 1 == chunks;
        let granule = if last {
            (total + pre_skip) as u64
        } else {
            ((i + 1) * PACKET_SAMPLES) as u64
        };
        ogg.packet(&buf[..n], granule);
        if last {
            ogg.flush(FLAG_EOS);
        } else if ogg.packets_on_page() >= PACKETS_PER_PAGE {
            ogg.flush(0);
        }
    }
    Ok(ogg.into_bytes())
}

/// The MSC1767 waveform of a recording: up to [`WAVEFORM_POINTS`] values from 0 to
/// [`WAVEFORM_MAX`], each the loudest 10 ms frame of its slice on the meter's dB scale.
#[must_use]
pub fn waveform(samples: &[i16]) -> Vec<u16> {
    if samples.is_empty() {
        return Vec::new();
    }
    let frames: Vec<f32> = samples
        .chunks(crate::FRAME_SAMPLES)
        .map(|f| crate::level_percent(crate::rms(f)))
        .collect();
    let points = frames.len().min(WAVEFORM_POINTS);
    (0..points)
        .map(|p| {
            let start = p * frames.len() / points;
            let end = ((p + 1) * frames.len() / points).max(start + 1);
            let loudest = frames[start..end].iter().copied().fold(0.0, f32::max);
            (loudest / 100.0 * f32::from(WAVEFORM_MAX)).round() as u16
        })
        .collect()
}

/// Duration of 48 kHz samples in milliseconds.
#[must_use]
pub fn duration_ms(samples: usize) -> u64 {
    samples as u64 * 1000 / u64::from(SAMPLE_RATE)
}

const FLAG_CONTINUED: u8 = 0x01;
const FLAG_BOS: u8 = 0x02;
const FLAG_EOS: u8 = 0x04;

fn opus_head(pre_skip: u16) -> Vec<u8> {
    let mut h = Vec::with_capacity(19);
    h.extend_from_slice(b"OpusHead");
    h.push(1); // version
    h.push(1); // channels
    h.extend_from_slice(&pre_skip.to_le_bytes());
    h.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    h.extend_from_slice(&0i16.to_le_bytes()); // output gain
    h.push(0); // channel mapping family
    h
}

fn opus_tags() -> Vec<u8> {
    let vendor = b"gacast";
    let mut t = Vec::new();
    t.extend_from_slice(b"OpusTags");
    t.extend_from_slice(&(vendor.len() as u32).to_le_bytes());
    t.extend_from_slice(vendor);
    t.extend_from_slice(&0u32.to_le_bytes()); // no user comments
    t
}

/// The most lacing values one Ogg page holds: its segment count is one byte.
const MAX_SEGMENTS: usize = 255;
/// A lacing value of 255 says the packet goes on in the next segment.
const FULL_SEGMENT: usize = 255;
/// The page's granule position when no packet ends on it (RFC 3533: -1).
const NO_GRANULE: u64 = u64::MAX;

/// Lays packets out on Ogg pages of at most [`MAX_SEGMENTS`] segments. A packet that does
/// not fit on the page goes on in the next one, which then carries the continued flag.
struct OggWriter {
    out: Vec<u8>,
    serial: u32,
    seq: u32,
    lacing: Vec<u8>,
    body: Vec<u8>,
    /// The granule of the last packet that ended on this page.
    granule: Option<u64>,
    /// Packets that ended on this page.
    ended: usize,
    /// The page starts with the rest of a packet from the page before.
    continued: bool,
}

impl OggWriter {
    fn new(serial: u32) -> Self {
        Self {
            out: Vec::new(),
            serial,
            seq: 0,
            lacing: Vec::new(),
            body: Vec::new(),
            granule: None,
            ended: 0,
            continued: false,
        }
    }

    /// A page of its own for a header packet, granule 0.
    fn header_page(&mut self, flags: u8, packet: &[u8]) {
        self.packet(packet, 0);
        self.flush(flags);
    }

    /// Adds `data` as one packet that ends at `granule`. Full pages go out on the way.
    fn packet(&mut self, data: &[u8], granule: u64) {
        let mut rest = data;
        loop {
            if self.lacing.len() == MAX_SEGMENTS {
                self.flush(0);
            }
            let take = rest.len().min(FULL_SEGMENT);
            self.lacing.push(take as u8);
            self.body.extend_from_slice(&rest[..take]);
            rest = &rest[take..];
            // A segment shorter than 255, even an empty one, ends the packet.
            if take < FULL_SEGMENT {
                self.granule = Some(granule);
                self.ended += 1;
                return;
            }
        }
    }

    fn packets_on_page(&self) -> usize {
        self.ended
    }

    /// Writes out the page with what it holds, if anything, and `flags`.
    fn flush(&mut self, flags: u8) {
        if self.lacing.is_empty() {
            return;
        }
        let flags = flags | if self.continued { FLAG_CONTINUED } else { 0 };
        write_page(
            &mut self.out,
            self.serial,
            self.seq,
            self.granule.unwrap_or(NO_GRANULE),
            flags,
            &self.lacing,
            &self.body,
        );
        self.seq += 1;
        // The last segment was full: its packet goes on in the next page.
        self.continued = self.lacing.last() == Some(&(FULL_SEGMENT as u8));
        self.lacing.clear();
        self.body.clear();
        self.granule = None;
        self.ended = 0;
    }

    fn into_bytes(mut self) -> Vec<u8> {
        self.flush(0);
        self.out
    }
}

/// Writes one page. `lacing` holds at most [`MAX_SEGMENTS`] values.
fn write_page(
    out: &mut Vec<u8>,
    serial: u32,
    seq: u32,
    granule: u64,
    flags: u8,
    lacing: &[u8],
    body: &[u8],
) {
    debug_assert!(lacing.len() <= MAX_SEGMENTS);
    let start = out.len();
    out.extend_from_slice(b"OggS");
    out.push(0); // version
    out.push(flags);
    out.extend_from_slice(&granule.to_le_bytes());
    out.extend_from_slice(&serial.to_le_bytes());
    out.extend_from_slice(&seq.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // CRC, filled in below
    out.push(lacing.len() as u8);
    out.extend_from_slice(lacing);
    out.extend_from_slice(body);
    let crc = ogg_crc(&out[start..]);
    out[start + 22..start + 26].copy_from_slice(&crc.to_le_bytes());
}

/// The Ogg page checksum: CRC-32, polynomial 0x04c11db7, no reflection, zero start.
fn ogg_crc(data: &[u8]) -> u32 {
    let mut crc = 0u32;
    for &b in data {
        crc ^= u32::from(b) << 24;
        for _ in 0..8 {
            crc = if crc & 0x8000_0000 != 0 {
                (crc << 1) ^ 0x04c1_1db7
            } else {
                crc << 1
            };
        }
    }
    crc
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AudioSource, FRAME_SAMPLES, ToneSource, goertzel_ratio};

    fn tone(ms: usize) -> Vec<i16> {
        let mut src = ToneSource::new(440.0);
        let mut out = vec![0i16; ms / 10 * FRAME_SAMPLES];
        for f in out.chunks_mut(FRAME_SAMPLES) {
            src.read(f);
        }
        out
    }

    #[test]
    fn an_encoded_tone_decodes_back_to_the_same_tone_and_length() {
        let pcm = tone(1500);
        let bytes = encode_ogg_opus(&pcm).unwrap();
        assert_eq!(&bytes[..4], b"OggS");
        let decoded = crate::decode(bytes, Some("audio/ogg")).unwrap();
        // The pre-skip and the last granule trim the output to the input's length.
        let diff = decoded.samples.len().abs_diff(pcm.len());
        assert!(
            diff <= PACKET_SAMPLES,
            "{} vs {}",
            decoded.samples.len(),
            pcm.len()
        );
        let middle = &decoded.samples[24_000..48_000];
        assert!(goertzel_ratio(middle, 440.0, SAMPLE_RATE) > 0.5);
    }

    /// One page read back: its flags, granule, lacing values and body. Checks the checksum.
    struct Page {
        flags: u8,
        granule: u64,
        lacing: Vec<u8>,
        body: Vec<u8>,
    }

    fn read_pages(mut bytes: &[u8]) -> Vec<Page> {
        let mut out = Vec::new();
        while !bytes.is_empty() {
            assert_eq!(&bytes[..4], b"OggS", "page {} starts wrong", out.len());
            let segments = usize::from(bytes[26]);
            let lacing = bytes[27..27 + segments].to_vec();
            let len: usize = lacing.iter().map(|l| usize::from(*l)).sum();
            let end = 27 + segments + len;
            let mut header = bytes[..end].to_vec();
            let crc = u32::from_le_bytes(header[22..26].try_into().unwrap());
            header[22..26].fill(0);
            assert_eq!(ogg_crc(&header), crc, "page {}", out.len());
            out.push(Page {
                flags: bytes[5],
                granule: u64::from_le_bytes(bytes[6..14].try_into().unwrap()),
                lacing,
                body: bytes[27 + segments..end].to_vec(),
            });
            bytes = &bytes[end..];
        }
        out
    }

    /// The packets of `pages`, put back together across page boundaries.
    fn read_packets(pages: &[Page]) -> Vec<Vec<u8>> {
        let mut packets = Vec::new();
        let mut partial: Option<Vec<u8>> = None;
        for (n, page) in pages.iter().enumerate() {
            let continued = page.flags & FLAG_CONTINUED != 0;
            assert_eq!(continued, partial.is_some(), "continued flag of page {n}");
            let mut at = 0;
            let mut ended = false;
            for l in &page.lacing {
                let l = usize::from(*l);
                partial
                    .get_or_insert_with(Vec::new)
                    .extend_from_slice(&page.body[at..at + l]);
                at += l;
                if l < FULL_SEGMENT {
                    packets.push(partial.take().unwrap());
                    ended = true;
                }
            }
            if !ended {
                assert_eq!(page.granule, NO_GRANULE, "page {n} ends no packet");
            }
        }
        assert!(partial.is_none(), "the last packet is cut off");
        packets
    }

    #[test]
    fn big_packets_spread_over_pages_of_at_most_255_segments() {
        // 50 packets of 4000 bytes need 800 segments: more than one page holds.
        let mut sent: Vec<Vec<u8>> = (0..50u8).map(|i| vec![i; 4000]).collect();
        // One packet bigger than a whole page, and one a multiple of 255 long.
        sent.push((0..70_000u32).map(|i| (i % 251) as u8).collect());
        sent.push(vec![7; 255 * 3]);
        sent.push(vec![9; 10]);
        let mut ogg = OggWriter::new(1);
        ogg.header_page(FLAG_BOS, &opus_head(312));
        for (i, p) in sent.iter().enumerate() {
            ogg.packet(p, (i as u64 + 1) * PACKET_SAMPLES as u64);
            if i + 1 == sent.len() {
                ogg.flush(FLAG_EOS);
            } else if ogg.packets_on_page() >= PACKETS_PER_PAGE {
                ogg.flush(0);
            }
        }
        let pages = read_pages(&ogg.into_bytes());
        assert!(pages.len() > 4, "{} pages", pages.len());
        assert!(pages.iter().all(|p| p.lacing.len() <= MAX_SEGMENTS));
        assert!(pages.iter().any(|p| p.flags & FLAG_CONTINUED != 0));
        assert_eq!(pages[0].flags, FLAG_BOS);
        assert_eq!(pages.last().unwrap().flags & FLAG_EOS, FLAG_EOS);
        assert_eq!(
            pages.last().unwrap().granule,
            sent.len() as u64 * PACKET_SAMPLES as u64
        );
        let got = read_packets(&pages);
        assert_eq!(got[0], opus_head(312));
        assert_eq!(&got[1..], &sent[..]);
    }

    #[test]
    fn an_encoded_file_has_whole_pages_and_packets() {
        let bytes = encode_ogg_opus(&tone(2500)).unwrap();
        let pages = read_pages(&bytes);
        let packets = read_packets(&pages);
        // OpusHead, OpusTags, then 20 ms packets.
        assert_eq!(&packets[0][..8], b"OpusHead");
        assert_eq!(&packets[1][..8], b"OpusTags");
        assert!(packets.len() >= 2 + 125, "{}", packets.len());
    }

    #[test]
    fn the_page_checksum_matches_the_ogg_reference() {
        // CRC-32/POSIX check value without its final xor.
        assert_eq!(ogg_crc(b"123456789"), 0x89a1_897f);
    }

    #[test]
    fn nothing_to_encode_is_an_error() {
        assert!(matches!(encode_ogg_opus(&[]), Err(EncodeError::Empty)));
    }

    #[test]
    fn the_waveform_has_at_most_a_hundred_values_on_the_1024_scale() {
        let mut pcm = tone(3000);
        pcm.extend(std::iter::repeat_n(0, 48_000));
        let w = waveform(&pcm);
        assert_eq!(w.len(), WAVEFORM_POINTS);
        assert!(w.iter().all(|v| *v <= WAVEFORM_MAX));
        assert!(w[10] > 700, "{w:?}");
        assert_eq!(w[99], 0);
        assert_eq!(waveform(&tone(200)).len(), 20);
        assert_eq!(duration_ms(pcm.len()), 4000);
    }
}
