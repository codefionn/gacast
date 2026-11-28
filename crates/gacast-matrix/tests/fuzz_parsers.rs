//! Fuzz harness for the pure parsers at the homeserver/room-content trust boundary:
//! the `formatted_body` HTML subset, mention pills, link safety, OpenGraph previews and
//! bounded image decoding. Deterministic: a seeded PRNG plus any corpus files under
//! `security-audit/corpus/<target>/`. No network, no process spawning.
//!
//! Run: `cargo test -p gacast-matrix --test fuzz_parsers --release -- --nocapture`

use gacast_core::{RichBody, TextKind};
use gacast_matrix::fuzz::{
    MAX_AUTO_MEDIA_BYTES, decode_bounded_image, decode_scaled, mark_everyone, parse, parse_preview,
    rich_body, safe_link, target_of,
};

/// xorshift64* PRNG: deterministic across runs and platforms.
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

const SEED: u64 = 0x9E3779B97F4A7C15;
const ITERS: usize = 20_000;
fn iters() -> usize {
    std::env::var("FUZZ_ITERS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(ITERS)
}

/// Replays every file of `security-audit/corpus/<name>/` through `f` when the directory exists.
fn corpus(name: &str, f: impl Fn(&[u8])) {
    let dir = format!(
        "{}/../../security-audit/corpus/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            if let Ok(bytes) = std::fs::read(entry.path()) {
                f(&bytes);
            }
        }
    }
}

const TAGS: &[&str] = &[
    "b",
    "strong",
    "i",
    "em",
    "u",
    "s",
    "del",
    "strike",
    "code",
    "a",
    "span",
    "img",
    "br",
    "p",
    "div",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "blockquote",
    "pre",
    "ul",
    "ol",
    "li",
    "mx-reply",
    "script",
    "style",
    "head",
    "title",
    "template",
    "iframe",
    "font",
    "unknown",
    "svg",
    "math",
];

const HREF_SCHEMES: &[&str] = &[
    "https://matrix.to/#/@a:x",
    "https://matrix.to/#/%23r:x",
    "https://matrix.to/#/!r:x?via=x",
    "http://x/",
    "HTTP://X/",
    "mailto:a@b",
    "javascript:alert(1)",
    "data:text/html,<script>",
    "file:///etc/passwd",
    "mxc://h/m",
    "vbscript:x",
    "  https://spaces.example/a%20b  ",
    "https://",
    "https://matrix.to/#/@a:x?via=evil#@b:y",
    "//evil.com",
    "\\\\evil",
    "https://matrix.to/#/%40a%3Ax\n",
];

// The bidi-override and Arabic-mark characters are there on purpose: they must never reach
// the UI as-is.
#[allow(clippy::invisible_characters)]
const TEXTS: &[&str] = &[
    "hello",
    "@room",
    "@roomy",
    " ",
    "\n\t",
    "a<b",
    "x&y",
    "\u{202E}tpircs",
    "\u{061C}",
    "émoji 🎉",
    "]]>",
    "</p>",
    "<",
    ">",
    "&amp;",
    " ­",
];

fn gen_html(rng: &mut Rng) -> String {
    let mut out = String::new();
    let parts = 1 + rng.below(60);
    for _ in 0..parts {
        match rng.below(10) {
            0..=4 => out.push_str(TEXTS[rng.below(TEXTS.len())]),
            5 => {
                let tag = TAGS[rng.below(TAGS.len())];
                out.push('<');
                out.push_str(tag);
                if rng.below(3) == 0 {
                    match rng.below(4) {
                        0 => out.push_str(" href=\""),
                        1 => out.push_str(" href='"),
                        2 => out.push_str(" href="),
                        _ => out.push_str(" data-mx-spoiler=\""),
                    }
                    out.push_str(HREF_SCHEMES[rng.below(HREF_SCHEMES.len())]);
                    if rng.below(4) != 0 {
                        out.push_str(if rng.below(2) == 0 { "\"" } else { "'" });
                    }
                }
                if rng.below(4) == 0 {
                    out.push_str(" alt=\"cat\" src=\"x\" onerror=\"y\"");
                }
                if rng.below(4) == 0 {
                    out.push_str(" start=\"");
                    out.push_str(&rng.below(100).to_string());
                    out.push('"');
                }
                out.push('>');
            }
            6 => {
                let tag = TAGS[rng.below(TAGS.len())];
                out.push_str("</");
                out.push_str(tag);
                out.push('>');
            }
            7 => {
                // Deep nesting burst.
                let tag = TAGS[rng.below(TAGS.len())];
                for _ in 0..1 + rng.below(200) {
                    out.push('<');
                    out.push_str(tag);
                    out.push('>');
                }
            }
            8 => out.push_str(&rng.text(40)),
            _ => out.push_str("<!-- comment -->"),
        }
    }
    out
}

fn check_html(input: &str) {
    let blocks = parse(input);
    assert!(blocks.len() <= 512, "blocks cap exceeded: {}", blocks.len());
    let mut words = String::new();
    for block in &blocks {
        for span in block.spans() {
            if let Some(link) = &span.link {
                assert!(safe_link(link), "unsafe link kept: {link:?} in {input:?}");
            }
            if span.mention.is_some() {
                assert!(span.link.is_some(), "mention without link in {input:?}");
            }
            words.push_str(&span.text);
        }
    }
    // Whitespace collapsing never grows text; `<br>` in a list item adds one space each.
    assert!(
        words.chars().count() <= input.chars().count() * 2 + 8,
        "output grew past input: {} vs {}",
        words.chars().count(),
        input.chars().count()
    );

    // `mark_everyone` must never lose or add words.
    let mut rich = rich_body(TextKind::Text, input, Some(input));
    let before = rich.words();
    mark_everyone(&mut rich);
    assert_eq!(before, rich.words(), "mark_everyone changed the words");
    for span in rich.blocks.iter().flat_map(|b| b.spans()) {
        if let Some(link) = &span.link {
            assert!(safe_link(link), "unsafe link after pills: {link:?}");
        }
    }
}

#[test]
fn fuzz_html_subset() {
    corpus("html", |bytes| check_html(&String::from_utf8_lossy(bytes)));
    let mut rng = Rng(SEED);
    for i in 0..iters() {
        let html = gen_html(&mut rng);
        check_html(&html);
        if i % 5_000 == 0 {
            // Raw noise as UTF-8 lossy, sometimes truncated mid-tag.
            let raw = rng.blob(2_001);
            let s = String::from_utf8_lossy(&raw);
            let cut = rng.below(s.len() + 1);
            let cut = s
                .char_indices()
                .map(|(i, _)| i)
                .chain(std::iter::once(s.len()))
                .take_while(|&i| i <= cut)
                .last()
                .unwrap_or(0);
            check_html(&s[..cut]);
        }
    }
}

#[test]
fn fuzz_link_targets() {
    let mut rng = Rng(SEED ^ 0xA5A5);
    corpus("links", |bytes| {
        let _ = target_of(&String::from_utf8_lossy(bytes));
    });
    for _ in 0..iters() {
        let href = HREF_SCHEMES[rng.below(HREF_SCHEMES.len())].to_owned();
        let mut href = href;
        if rng.below(2) == 0 {
            href.push_str(&rng.text(30));
        }
        if let Some(target) = target_of(&href) {
            // A mention pill always comes from a matrix.to link that safe_link accepts.
            assert!(
                safe_link(&href),
                "pill from unsafe link {href:?} -> {target:?}"
            );
        }
        assert!(!safe_link("javascript:x"));
        assert!(!safe_link("data:x"));
        assert!(!safe_link(""));
    }
}

#[test]
fn fuzz_opengraph_preview() {
    let mut rng = Rng(SEED ^ 0x1234);
    let keys = [
        "og:title",
        "og:description",
        "og:image",
        "matrix:image:size",
        "x",
    ];
    for _ in 0..iters() {
        let mut map = serde_json::Map::new();
        for _ in 0..1 + rng.below(5) {
            let key = keys[rng.below(keys.len())].to_owned();
            let value = match rng.below(4) {
                0 => serde_json::Value::String(format!("mxc://h/{}", rng.below(1000))),
                1 => serde_json::Value::String(format!("https://x/{}.png", rng.below(1000))),
                2 => serde_json::Value::String(rng.text(50)),
                _ => serde_json::Value::from(rng.below(100)),
            };
            map.insert(key, value);
        }
        let og = serde_json::Value::Object(map);
        let (title, description, image) = parse_preview(&og);
        for text in [title, description].into_iter().flatten() {
            assert!(!text.trim().is_empty());
        }
        if let Some(mxc) = image {
            assert!(mxc.as_str().starts_with("mxc://"), "non-mxc image: {mxc}");
        }
    }
}

const MAGICS: &[&[u8]] = &[
    b"\x89PNG\r\n\x1a\n",
    b"\xFF\xD8\xFF",
    b"GIF89a",
    b"RIFF",
    b"BM",
    b"\x00\x00\x00\x18ftyp",
    b"OggS",
    b"fLaC",
    b"ID3",
    b"RIFF",
    b"\x1A\x45\xDF\xA3",
];

#[test]
fn fuzz_bounded_image_decode() {
    corpus("images", |bytes| {
        let _ = decode_bounded_image(bytes);
        let _ = decode_scaled(bytes, 480);
    });
    let mut rng = Rng(SEED ^ 0xBEEF);
    for _ in 0..3_000 {
        let mut bytes = Vec::new();
        if rng.below(2) == 0 {
            bytes.extend_from_slice(MAGICS[rng.below(MAGICS.len())]);
        }
        bytes.extend_from_slice(&rng.blob(64 * 1024));
        if bytes.len() > MAX_AUTO_MEDIA_BYTES {
            continue;
        }
        if let Ok(img) = decode_bounded_image(&bytes) {
            assert!(img.width() <= 8192, "width {} past limit", img.width());
            assert!(img.height() <= 8192, "height {} past limit", img.height());
            assert!(
                (img.width() as u64) * (img.height() as u64) * 4 <= 64 * 1024 * 1024,
                "allocation {} past limit",
                img.width() as u64 * img.height() as u64 * 4
            );
        }
        if let Ok(t) = decode_scaled(&bytes, 480) {
            assert!(
                t.width <= 480 && t.height <= 480,
                "{}x{}",
                t.width,
                t.height
            );
            assert_eq!(t.rgba.len(), (t.width * t.height * 4) as usize);
        }
    }
}

#[test]
fn rich_body_invariants() {
    let mut rng = Rng(SEED ^ 0x77);
    for _ in 0..5_000 {
        let body = rng.text(200);
        let html = rng.below(2).eq(&0).then(|| gen_html(&mut rng));
        let rich: RichBody = rich_body(TextKind::Text, &body, html.as_deref());
        assert_eq!(rich.plain, body);
        let blocks_text: String = rich
            .blocks
            .iter()
            .flat_map(|b| b.spans().iter().map(|s| s.text.as_str()))
            .collect();
        let html_chars = html.as_deref().map_or(0, |h| h.chars().count());
        assert!(blocks_text.chars().count() <= 2 * body.chars().count() + 2 * html_chars + 8);
    }
}
