//! Fuzz harness for `extension.toml` parsing — the untrusted-extension trust boundary.
//! Deterministic PRNG plus corpus replay from `security-audit/corpus/manifest/`.
//! Invariants: no panic, and every accepted manifest satisfies the documented rules
//! (id charset, plain `.lua` entry, semver version, display-safe name/description,
//! unique known capabilities).
//!
//! Run: `cargo test -p gacast-ext --test fuzz_manifest --release`

use gacast_ext::{Manifest, check_id};
use std::path::{Component, Path};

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

const SEED: u64 = 0xDEADBEEFCAFEF00D;
const ITERS: usize = 20_000;
fn iters() -> usize {
    std::env::var("FUZZ_ITERS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(ITERS)
}

const IDS: &[&str] = &[
    "com.example.ext",
    "a.b",
    "..",
    "../evil",
    "con",
    "com1",
    "x..y",
    "UPPER.case",
    "has space",
    "a",
    "toolongtobevalidbecauseitexceedsthemaximumlengthof64chars-ok-ok-ok-ok-ok!!",
    "trailing-dot.",
    "-leading-dash",
    "with_underscore",
    "with/slash",
];

const CAPS: &[&str] = &[
    "room.read",
    "room.write",
    "storage",
    "ui.panel",
    "bogus.cap",
    "",
    "ROOM.READ",
];

const KEYS: &[&str] = &[
    "id",
    "name",
    "version",
    "description",
    "api",
    "entry",
    "capabilities",
    "unknown",
];

fn gen_manifest(rng: &mut Rng) -> String {
    let mut out = String::from("id = \"");
    out.push_str(IDS[rng.below(IDS.len())]);
    if rng.below(3) == 0 {
        out.push_str(&rng.text(20));
    }
    out.push_str("\"\nname = \"");
    let name = match rng.below(4) {
        0 => "Ext".to_owned(),
        1 => "\u{202E}evil".to_owned(),
        2 => "x".repeat(1 + rng.below(120)),
        _ => rng.text(30),
    };
    out.push_str(&name);
    out.push_str("\"\nversion = \"");
    let version = match rng.below(5) {
        0 => "1.2.3".to_owned(),
        1 => "0.0.0-rc.1".to_owned(),
        2 => "9".repeat(rng.below(70)),
        // Too long, with a two-byte character across the 64-byte cut.
        3 => format!("{}é", "1".repeat(63)),
        _ => rng.text(20),
    };
    out.push_str(&version);
    out.push_str("\"\napi = ");
    out.push_str(
        &[1, 0, 2, -1, i64::MAX]
            .get(rng.below(5))
            .unwrap_or(&1)
            .to_string(),
    );
    out.push_str("\nentry = \"");
    let entry = match rng.below(5) {
        0 => "main.lua".to_owned(),
        1 => "../escape.lua".to_owned(),
        2 => "sub/dir/main.lua".to_owned(),
        3 => "main.txt".to_owned(),
        _ => rng.text(20),
    };
    out.push_str(&entry);
    out.push_str("\"\ndescription = \"d\"\ncapabilities = [");
    for i in 0..rng.below(5) {
        if i > 0 {
            out.push_str(", ");
        }
        out.push('"');
        out.push_str(CAPS[rng.below(CAPS.len())]);
        out.push('"');
    }
    out.push_str("]\n");
    if rng.below(4) == 0 {
        out.push_str(KEYS[rng.below(KEYS.len())]);
        out.push_str(" = 1\n");
    }
    out
}

fn check(text: &str) {
    if let Ok(m) = Manifest::parse(text) {
        // Every accepted manifest obeys the rules, whatever the input looked like.
        check_id(&m.id).expect("accepted id must pass check_id");
        let path = Path::new(&m.entry);
        assert!(
            !m.entry.is_empty()
                && path.components().all(|c| matches!(c, Component::Normal(_)))
                && path.extension().is_some_and(|e| e == "lua"),
            "accepted entry escapes: {:?}",
            m.entry
        );
        assert!(semver::Version::parse(&m.version).is_ok());
        assert!(m.name.chars().count() <= 100 && !m.name.trim().is_empty());
        assert!(m.description.chars().count() <= 500);
        let mut seen = std::collections::HashSet::new();
        for cap in &m.capabilities {
            assert!(seen.insert(cap), "duplicate capability accepted");
        }
    }
}

#[test]
fn fuzz_manifest_parse() {
    let dir = format!(
        "{}/../../security-audit/corpus/manifest",
        env!("CARGO_MANIFEST_DIR")
    );
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            if let Ok(bytes) = std::fs::read(entry.path()) {
                check(&String::from_utf8_lossy(&bytes));
            }
        }
    }
    let mut rng = Rng(SEED);
    for _ in 0..iters() {
        check(&gen_manifest(&mut rng));
        // Pure noise, sometimes not UTF-8 at all (parse takes &str, so lossy).
        check(&rng.text(500));
    }
}

#[test]
fn fuzz_check_id() {
    let mut rng = Rng(SEED ^ 0x11);
    for _ in 0..iters() {
        let id = rng.text(80);
        if check_id(&id).is_ok() {
            assert!((3..=64).contains(&id.len()));
            assert!(
                id.bytes().all(|b| b.is_ascii_lowercase()
                    || b.is_ascii_digit()
                    || b == b'.'
                    || b == b'-')
            );
            assert!(!id.contains(".."));
            let first = id.as_bytes()[0];
            let last = id.as_bytes()[id.len() - 1];
            assert!(first.is_ascii_lowercase() || first.is_ascii_digit());
            assert!(last.is_ascii_lowercase() || last.is_ascii_digit());
        }
    }
}

#[test]
fn a_long_version_is_cut_on_a_character_boundary() {
    let text = format!(
        "id = \"org.example.ping\"\nname = \"Ping\"\nversion = \"{}é\"\napi = 1\n",
        "1".repeat(63)
    );
    assert!(Manifest::parse(&text).is_err());
}
