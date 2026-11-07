//! SOUL rule 10: colors and sizes come from the theme module, never from a
//! literal in a view. This test reads every file under `src/views` and fails on
//! a color constructor or a number other than 0 and 1.

use std::path::Path;

/// One offending token and its line.
#[derive(Debug, PartialEq, Eq)]
struct Hit {
    line: usize,
    token: String,
}

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Finds literals the views must not contain. Skips comments, string and char
/// literals. Flags `Color::...`, `rgb(...)`, `rgba(...)`, hex colors and numbers
/// other than the integers 0 and 1. `Attribute::Color` is fine.
fn scan(source: &str) -> Vec<Hit> {
    let chars: Vec<char> = source.chars().collect();
    let mut hits = Vec::new();
    let mut line = 1;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\n' {
            line += 1;
            i += 1;
        } else if c == '/' && chars.get(i + 1) == Some(&'/') {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
        } else if c == '/' && chars.get(i + 1) == Some(&'*') {
            i += 2;
            while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                if chars[i] == '\n' {
                    line += 1;
                }
                i += 1;
            }
            i += 2;
        } else if c == '"' {
            i += 1;
            while i < chars.len() && chars[i] != '"' {
                if chars[i] == '\\' {
                    i += 1;
                }
                if chars.get(i) == Some(&'\n') {
                    line += 1;
                }
                i += 1;
            }
            i += 1;
        } else if c == '\'' {
            // A char literal, or a lifetime. A literal closes within a few chars.
            let close = (i + 2..i + 5).find(|&j| chars.get(j) == Some(&'\''));
            match close {
                Some(j) if chars.get(i + 1) != Some(&'\'') => i = j + 1,
                _ => i += 1,
            }
        } else if c.is_ascii_digit() && (i == 0 || !is_ident(chars[i - 1])) {
            let start = i;
            while i < chars.len() {
                let d = chars[i];
                let fraction = d == '.' && chars.get(i + 1).is_some_and(char::is_ascii_digit);
                if d.is_alphanumeric() || d == '_' || fraction {
                    i += 1;
                } else {
                    break;
                }
            }
            let token: String = chars[start..i].iter().collect();
            if token != "0" && token != "1" {
                hits.push(Hit { line, token });
            }
        } else if c.is_alphabetic() || c == '_' {
            let start = i;
            while i < chars.len() && is_ident(chars[i]) {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            let next: String = chars[i..].iter().take(2).collect();
            let builds_color = (word == "Color" && next == "::")
                || (matches!(word.as_str(), "rgb" | "rgba") && next.starts_with('('));
            if builds_color {
                hits.push(Hit { line, token: word });
            }
        } else {
            i += 1;
        }
    }
    hits
}

#[test]
fn scanner_flags_color_and_size_literals() {
    let bad = "fn v() { Text::new(\"x\").size(14.0); let c = Color::rgb(1, 2, 3); }";
    let tokens: Vec<String> = scan(bad).into_iter().map(|h| h.token).collect();
    assert_eq!(tokens, vec!["14.0", "Color", "rgb", "2", "3"]);
    assert_eq!(
        scan("let w = 16;"),
        vec![Hit {
            line: 1,
            token: "16".into()
        }]
    );
    assert_eq!(scan("let c = 0xFF00AA;")[0].token, "0xFF00AA");
    assert_eq!(scan("let s = 12f32;")[0].token, "12f32");
    assert_eq!(scan("let c = Color::WHITE;")[0].token, "Color");
}

#[test]
fn scanner_allows_tokens_a_view_may_use() {
    let ok = r#"
        // 14.0 in a comment
        /* Color::rgb(1,2,3) */
        fn v<'a>(x: &'a str) -> usize {
            let s = "size 14.0 and Color::rgb";
            let c = 'x';
            Text::new(s).reactive_attr(Attribute::Color, move || c).width(size::FORM) + x.len().max(1) + 0
        }
    "#;
    assert_eq!(scan(ok), vec![]);
}

#[test]
fn view_files_have_no_color_or_size_literals() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/views");
    let mut checked = 0;
    let mut offenders = Vec::new();
    for entry in std::fs::read_dir(&dir).expect("src/views exists") {
        let path = entry.expect("dir entry").path();
        if path.extension().is_some_and(|e| e == "rs") {
            checked += 1;
            let source = std::fs::read_to_string(&path).expect("readable view file");
            for hit in scan(&source) {
                offenders.push(format!("{}:{}: {}", path.display(), hit.line, hit.token));
            }
        }
    }
    assert!(checked >= 8, "expected the view files, found {checked}");
    assert!(
        offenders.is_empty(),
        "literals outside the theme module:\n{}",
        offenders.join("\n")
    );
}
