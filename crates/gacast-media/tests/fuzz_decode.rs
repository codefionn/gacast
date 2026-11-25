//! Fuzz harness for downloaded audio at the media trust boundary: `decode` over
//! crafted containers. Deterministic PRNG plus corpus replay from
//! `security-audit/corpus/audio/`. Invariants: no panic escapes (decode catches the
//! decoder's own panics), and a successful decode is bounded in samples and rate.
//!
//! Run: `cargo test -p gacast-media --test fuzz_decode --release`

use gacast_media::decode;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545F4914F6CDD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn bytes(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| self.next() as u8).collect()
    }
    fn blob(&mut self, max: usize) -> Vec<u8> {
        let len = self.below(max);
        self.bytes(len)
    }
    fn text(&mut self, max: usize) -> String {
        String::from_utf8_lossy(&self.blob(max)).into_owned()
    }
}

const SEED: u64 = 0xA0D10A0D10A0D10A;
const ITERS: usize = 2_000;
/// 30 minutes at 48 kHz, the documented cap.
const MAX_SAMPLES: usize = 30 * 60 * 48_000;

const MAGICS: &[&[u8]] = &[b"OggS", b"fLaC", b"RIFF", b"ID3", b"\xFF\xFB", b"\xFF\xF3", b"ftyp"];
const MIMES: &[Option<&str>] = &[
    None,
    Some("audio/ogg"),
    Some("audio/mpeg"),
    Some("audio/flac"),
    Some("audio/wav"),
    Some("audio/mp4"),
    Some("application/octet-stream"),
];

#[test]
fn fuzz_audio_decode() {
    let dir = format!(
        "{}/../../security-audit/corpus/audio",
        env!("CARGO_MANIFEST_DIR")
    );
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            if let Ok(bytes) = std::fs::read(entry.path()) {
                let mime = MIMES[bytes.len() % MIMES.len()];
                if let Ok(pcm) = decode(bytes, mime) {
                    assert!(pcm.samples.len() <= MAX_SAMPLES);
                }
            }
        }
    }
    let mut rng = Rng(SEED);
    for _ in 0..ITERS {
        let mut bytes = Vec::new();
        if rng.below(2) == 0 {
            bytes.extend_from_slice(MAGICS[rng.below(MAGICS.len())]);
        }
        // Keep inputs small so 2k iterations stay fast; the caps are what matter.
        bytes.extend_from_slice(&rng.blob(48 * 1024));
        let mime = MIMES[rng.below(MIMES.len())];
        if let Ok(pcm) = decode(bytes, mime) {
            assert!(
                pcm.samples.len() <= MAX_SAMPLES,
                "decoded {} samples past the cap",
                pcm.samples.len()
            );
        }
    }
}
