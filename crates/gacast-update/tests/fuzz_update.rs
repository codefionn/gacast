//! Fuzz harness for the downloaded-release trust boundary: manifest verification
//! (`verify`), platform/file validation, the `newer` version comparison and the
//! AppImage section parser the release tooling reads signatures with.
//! Deterministic PRNG plus corpus replay from `security-audit/corpus/update/`.
//!
//! Run: `cargo test -p gacast-update --test fuzz_update --release`

use gacast_update::{SigningKey, newer, verify};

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

const SEED: u64 = 0x5EED5EED5EED5EED;
/// Post-quantum signing is slow in debug builds, so keep the loop small; the noise
/// half of each iteration needs no signature at all.
const ITERS: usize = 2_000;

const VERSIONS: &[&str] = &[
    "0.1.0",
    "v0.2.0",
    "1.0.0-rc.1",
    "1.0.0",
    "1.0.0+build",
    "10.20.30",
    "0.0.0",
    "1..2",
    "a.b.c",
    "",
    "v",
    "1.0.0-",
    "99999999999999999999.0.0",
];

const NAMES: &[&str] = &[
    "gacast.exe",
    "..",
    ".",
    "a/b",
    "a\\b",
    "",
    "x?y",
    "x%2Fy",
    "nul",
    "with space.exe",
    "gacast.AppImage",
];

fn gen_manifest(rng: &mut Rng) -> Vec<u8> {
    let version = VERSIONS[rng.below(VERSIONS.len())];
    let platform = ["windows-x86_64", "linux-x86_64", "", "other"][rng.below(4)];
    let mut files = String::new();
    for i in 0..rng.below(4) {
        if i > 0 {
            files.push(',');
        }
        let name = NAMES[rng.below(NAMES.len())];
        let path = NAMES[rng.below(NAMES.len())];
        let size = [0u64, 1, 100, u64::MAX, 2 * 1024 * 1024 * 1024][rng.below(5)];
        let hash = match rng.below(3) {
            0 => "0".repeat(64),
            1 => format!("{:064x}", rng.next()),
            _ => rng.text(70),
        };
        files.push_str(&format!(
            "{{\"name\":\"{name}\",\"path\":\"{path}\",\"size\":{size},\"sha3_256\":\"{hash}\"}}"
        ));
    }
    format!("{{\"version\":\"{version}\",\"platform\":\"{platform}\",\"files\":[{files}]}}")
        .into_bytes()
}

#[test]
fn fuzz_verify() {
    let dir = format!(
        "{}/../../security-audit/corpus/update",
        env!("CARGO_MANIFEST_DIR")
    );
    if let Ok(entries) = std::fs::read_dir(&dir) {
        let key = SigningKey::generate().unwrap();
        for entry in entries.flatten() {
            if let Ok(manifest) = std::fs::read(entry.path()) {
                let sig = gacast_update::sign(&key, &manifest);
                let _ = verify(&key.public(), &manifest, &sig);
                let _ = verify(&key.public(), &manifest, "garbage");
            }
        }
    }
    let key = SigningKey::generate().unwrap();
    let mut rng = Rng(SEED);
    for _ in 0..ITERS {
        let manifest = gen_manifest(&mut rng);
        // Sometimes sign it for real, sometimes hand over noise as the signature.
        let sig = match rng.below(3) {
            0 => gacast_update::sign(&key, &manifest),
            1 => rng.text(200),
            _ => gacast_update::sign(&key, &rng.blob(100)),
        };
        if let Ok(m) = verify(&key.public(), &manifest, &sig) {
            // A verified manifest passed validate(): re-check the documented rules.
            assert!(!m.version.is_empty());
            assert!(
                m.version
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'+' | b'_'))
            );
            assert!(!m.files.is_empty());
            for f in &m.files {
                assert!(!f.name.is_empty() && f.name != "." && f.name != "..");
                assert!(!f.name.contains(['/', '\\', ':', '?', '#', '%', '\0']));
                assert!(!f.path.is_empty() && f.path != "." && f.path != "..");
                assert!(!f.path.contains(['/', '\\', ':', '?', '#', '%', '\0']));
                assert_eq!(f.sha3_256.len(), 64);
                assert!(
                    f.sha3_256
                        .bytes()
                        .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
                );
                assert!(f.size <= 2 * 1024 * 1024 * 1024);
            }
        }
        // Pure noise must never verify.
        let noise = rng.blob(300);
        assert!(verify(&key.public(), &noise, &gacast_update::sign(&key, &noise)).is_err());
    }
}

#[test]
fn fuzz_newer_is_a_strict_order() {
    let mut rng = Rng(SEED ^ 0x0DD);
    for _ in 0..ITERS {
        let a = VERSIONS[rng.below(VERSIONS.len())].to_owned();
        let b = VERSIONS[rng.below(VERSIONS.len())].to_owned();
        let (ab, ba) = (newer(&a, &b), newer(&b, &a));
        assert!(!(ab && ba), "newer is symmetric for {a:?} / {b:?}");
        assert!(!newer(&a, &a), "newer(x, x) for {a:?}");
    }
}

/// An ELF file that claims to be a type 2 AppImage, with section headers whose
/// offsets, sizes and name indices are random: the parser must reject or bound them,
/// never panic or read past the file.
fn gen_appimage(rng: &mut Rng) -> Vec<u8> {
    let len = 64 + rng.below(2048);
    let mut file = rng.bytes(len);
    file[..4].copy_from_slice(b"\x7fELF");
    if rng.below(8) != 0 {
        file[4] = 2;
        file[5] = 1;
        file[8..11].copy_from_slice(b"AI\x02");
    }
    let table = rng.below(len + 64) as u64;
    file[0x28..0x30].copy_from_slice(&table.to_le_bytes());
    let entry: u16 = if rng.below(4) == 0 {
        rng.next() as u16
    } else {
        64
    };
    file[0x3a..0x3c].copy_from_slice(&entry.to_le_bytes());
    let count = rng.below(12) as u16;
    file[0x3c..0x3e].copy_from_slice(&count.to_le_bytes());
    let names = rng.below(usize::from(count) + 2) as u16;
    file[0x3e..0x40].copy_from_slice(&names.to_le_bytes());
    // Sometimes plant the section names so the parser gets as far as the ranges.
    if rng.below(2) == 0 && len > 128 {
        let at = rng.below(len - 40);
        file[at..at + 22].copy_from_slice(b"\0.sha256_sig\0.sig_key\0");
    }
    file
}

#[test]
fn fuzz_appimage_sections() {
    use gacast_update::appimage;
    let mut rng = Rng(SEED ^ 0xA1);
    for _ in 0..ITERS * 10 {
        let file = gen_appimage(&mut rng);
        let Ok(sections) = appimage::sections(&file) else {
            assert!(appimage::digest(&file).is_err());
            continue;
        };
        assert!(sections.signature.end <= file.len() && sections.key.end <= file.len());
        assert!(!sections.signature.is_empty() && !sections.key.is_empty());
        assert!(
            sections.signature.end <= sections.key.start
                || sections.key.end <= sections.signature.start
        );
        let digest = appimage::digest(&file).unwrap();
        let mut signed = file.clone();
        if appimage::embed(&mut signed, b"s", b"k").is_ok() {
            assert_eq!(appimage::digest(&signed).unwrap(), digest);
            appimage::same_appimage(&file, &signed).unwrap();
        }
        let _ = appimage::signature(&file);
        let _ = appimage::same_appimage(&file, &file);
    }
}
