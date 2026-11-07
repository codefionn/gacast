//! SOUL rule 10 and the Stage 13 language rule: every word a view shows comes from the message
//! catalog, never from a literal in the view. This test reads every file under `src/views`
//! and fails when a string literal, or a `names::` constant (those are the English words the
//! tests look for), is passed to a call that makes text, a button, a label, a tooltip or an
//! accessible name. The ids of the catalog are literals too, but they go to `ui.t`, `ui.f` or
//! `ui.n`, which are not text calls.

use std::collections::BTreeSet;
use std::path::Path;

/// One offending argument and its line.
#[derive(Debug, PartialEq, Eq)]
struct Hit {
    line: usize,
    call: String,
    arg: String,
}

/// Calls whose arguments are words the user reads, or an accessible name. A path with `::` is
/// matched whole. A bare name is matched as a method (`.label(`) or as a free function.
const TEXT_CALLS: &[&str] = &[
    "Text::new",
    "Button::new",
    "Dialog::new",
    "ListRow::new",
    "Dropdown::new",
    "DropdownOption::new",
    "label",
    "tooltip",
    "alt",
    "placeholder",
    "display",
    "value",
    "name",
    "trailing",
    "subtitle",
    "muted",
    "muted_wrapped",
    "warning_wrapped",
    "heading",
    "label_line",
    "with_name",
    "with_label",
    "titled",
    "status_line",
    "error_line",
    "settings_card",
    "field",
    "muted_dynamic",
    "muted_dynamic_wrapped",
    "error_dynamic",
    "marker",
    "marker_body",
    "wrapping_marker",
    "subdued",
    "with_value",
    "reasoned",
    "Switch::new",
    "Radio::new",
    "Tab::new",
    "RichSpan::new",
    "TextInput::new",
    "Text::dynamic",
];

/// Calls that hand their argument on as it is, so a literal inside them is the text.
const WRAPPERS: &[&str] = &[
    "String::from",
    "Cow::from",
    "Cow::Borrowed",
    "Cow::Owned",
    "Box::from",
    "Arc::from",
    "Rc::from",
    "Some",
    "Into::into",
];

/// Structs whose text fields hold words the user reads, and those fields.
const TEXT_STRUCTS: &[&str] = &["Choice", "ServerIcon"];
const TEXT_FIELDS: &[&str] = &["name", "label", "tooltip"];

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The index after the string literal that starts at `i` (a `"`), or after a raw string.
fn skip_string(chars: &[char], mut i: usize) -> usize {
    // A raw string starts with r, then hashes, then the quote.
    let mut hashes = 0;
    let raw = i > 0 && chars[i - 1] == 'r'
        || (i > 1 && chars[i - 1] == '#' && {
            let mut j = i;
            while j > 0 && chars[j - 1] == '#' {
                j -= 1;
            }
            j > 0 && chars[j - 1] == 'r'
        });
    if raw {
        let mut j = i;
        while j > 0 && chars[j - 1] == '#' {
            hashes += 1;
            j -= 1;
        }
    }
    i += 1;
    while i < chars.len() {
        if raw {
            if chars[i] == '"' && (0..hashes).all(|h| chars.get(i + 1 + h) == Some(&'#')) {
                return i + 1 + hashes;
            }
        } else if chars[i] == '\\' {
            i += 1;
        } else if chars[i] == '"' {
            return i + 1;
        }
        i += 1;
    }
    i
}

/// The index after the char literal that starts at `i`, or `i + 1` for a lifetime.
fn skip_char(chars: &[char], i: usize) -> usize {
    let close = (i + 2..i + 5).find(|&j| chars.get(j) == Some(&'\''));
    match close {
        Some(j) if chars.get(i + 1) != Some(&'\'') => j + 1,
        _ => i + 1,
    }
}

/// The index after the comment that starts at `i`, if one does.
fn skip_comment(chars: &[char], i: usize) -> Option<usize> {
    if chars[i] != '/' {
        return None;
    }
    match chars.get(i + 1) {
        Some('/') => {
            let mut j = i;
            while j < chars.len() && chars[j] != '\n' {
                j += 1;
            }
            Some(j)
        }
        Some('*') => {
            let mut j = i + 2;
            while j + 1 < chars.len() && !(chars[j] == '*' && chars[j + 1] == '/') {
                j += 1;
            }
            Some(j + 2)
        }
        _ => None,
    }
}

/// The index after the group that opens at `i` with `open`.
fn skip_group(chars: &[char], i: usize, open: char, close: char) -> usize {
    let mut depth = 0;
    let mut j = i;
    while j < chars.len() {
        if let Some(end) = skip_comment(chars, j) {
            j = end;
            continue;
        }
        match chars[j] {
            '"' => {
                j = skip_string(chars, j);
                continue;
            }
            '\'' => {
                j = skip_char(chars, j);
                continue;
            }
            c if c == open => depth += 1,
            c if c == close => {
                depth -= 1;
                if depth == 0 {
                    return j + 1;
                }
            }
            _ => {}
        }
        j += 1;
    }
    j
}

/// Whether the literal holds words: any letter outside its `{placeholders}`.
fn has_words(literal: &str) -> bool {
    let mut inside = false;
    let mut chars = literal.chars();
    while let Some(c) = chars.next() {
        match c {
            // An escape such as \u{2026} or \n is not a word.
            '\\' => {
                chars.next();
            }
            '{' => inside = true,
            '}' => inside = false,
            c if !inside && c.is_alphabetic() => return true,
            _ => {}
        }
    }
    false
}

fn line_of(chars: &[char], at: usize) -> usize {
    1 + chars[..at].iter().filter(|&&c| c == '\n').count()
}

/// What is wrong with the argument `arg`, if anything: a literal with words at the top level of
/// the argument, a `format!` with such a literal, or an English `names::` constant.
fn offence(arg: &[char], locals: &BTreeSet<String>) -> Option<String> {
    let text: String = arg.iter().collect();
    let head = text.trim_start().trim_start_matches('&').trim_start();
    let first_path: String = head
        .chars()
        .take_while(|&c| is_ident(c) || c == ':')
        .collect();
    // The constants of a `names` module are the English words the tests look for.
    if first_path.contains("names::") {
        return Some(first_path);
    }
    // A local that was bound to a literal with words.
    let bare = head.trim_end().trim_end_matches(".clone()");
    if locals.contains(bare) {
        return Some(format!("the local {bare}"));
    }
    let mut depth = 0;
    let mut i = 0;
    while i < arg.len() {
        if let Some(end) = skip_comment(arg, i) {
            i = end;
            continue;
        }
        match arg[i] {
            '"' => {
                let end = skip_string(arg, i);
                let literal: String = arg[i + 1..end.saturating_sub(1)].iter().collect();
                if depth == 0 && has_words(&literal) {
                    return Some(format!("{literal:?}"));
                }
                i = end;
                continue;
            }
            '\'' => {
                i = skip_char(arg, i);
                continue;
            }
            '(' | '[' => {
                // A `format!(` at the top level is text too: look inside it.
                let before: String = arg[..i].iter().collect();
                let before = before.trim_end();
                if depth == 0
                    && (before.ends_with("format!")
                        || WRAPPERS.iter().any(|w| {
                            before.ends_with(w)
                                && !before[..before.len() - w.len()]
                                    .ends_with(|c: char| is_ident(c) || c == ':')
                        }))
                {
                    let end = skip_group(arg, i, '(', ')');
                    if let Some(found) = offence(&arg[i + 1..end.saturating_sub(1)], locals) {
                        return Some(found);
                    }
                    i = end;
                    continue;
                }
                depth += 1;
            }
            ')' | ']' => depth -= 1,
            // A closure at the top level (`|| expr`, `move || expr`) makes the text when it
            // runs: scan its body like the argument itself.
            '|' if depth == 0 && arg.get(i + 1) == Some(&'|') => {
                return offence(&arg[i + 2..], locals);
            }
            // The same with parameters: `|row| expr`.
            '|' if depth == 0 => {
                if let Some(close) = arg[i + 1..].iter().position(|&c| c == '|') {
                    return offence(&arg[i + 2 + close..], locals);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// Splits the arguments between `open` (the index of the `(`) and its closing paren at the
/// top-level commas.
fn arguments(chars: &[char], open: usize) -> Vec<(usize, Vec<char>)> {
    arguments_in(chars, open, '(', ')')
}

/// Like `arguments`, for a group opened by `open_ch` such as a struct literal's `{`.
fn arguments_in(
    chars: &[char],
    open: usize,
    open_ch: char,
    close_ch: char,
) -> Vec<(usize, Vec<char>)> {
    let end = skip_group(chars, open, open_ch, close_ch);
    let mut args = Vec::new();
    let mut current: Vec<char> = Vec::new();
    let mut start = open + 1;
    let mut depth = 0;
    let mut i = open + 1;
    while i + 1 < end {
        if let Some(next) = skip_comment(chars, i) {
            i = next;
            continue;
        }
        let c = chars[i];
        match c {
            '"' => {
                let next = skip_string(chars, i);
                current.extend(&chars[i..next]);
                i = next;
                continue;
            }
            '\'' => {
                let next = skip_char(chars, i);
                current.extend(&chars[i..next]);
                i = next;
                continue;
            }
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => {
                args.push((start, std::mem::take(&mut current)));
                start = i + 1;
                i += 1;
                continue;
            }
            _ => {}
        }
        current.push(c);
        i += 1;
    }
    if !current.iter().all(|c| c.is_whitespace()) {
        args.push((start, current));
    }
    args
}

/// The names of the locals that are bound to words: `let name = "Some words";`, also with a
/// type, `.to_owned()`, `.to_string()` or `String::from`. A text call that gets one of them
/// shows the words just as a literal would.
fn literal_locals(chars: &[char]) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let mut i = 0;
    while i < chars.len() {
        if let Some(end) = skip_comment(chars, i) {
            i = end;
            continue;
        }
        if chars[i] == '"' {
            i = skip_string(chars, i);
            continue;
        }
        let at_let = chars[i..].iter().take(4).collect::<String>() == "let "
            && (i == 0 || !is_ident(chars[i - 1]));
        if !at_let {
            i += 1;
            continue;
        }
        let mut j = i + 4;
        while chars.get(j).is_some_and(|c| c.is_whitespace()) {
            j += 1;
        }
        let name_start = j;
        while chars.get(j).is_some_and(|&c| is_ident(c)) {
            j += 1;
        }
        let mut name: String = chars[name_start..j].iter().collect();
        if name == "mut" {
            while chars.get(j).is_some_and(|c| c.is_whitespace()) {
                j += 1;
            }
            let from = j;
            while chars.get(j).is_some_and(|&c| is_ident(c)) {
                j += 1;
            }
            name = chars[from..j].iter().collect();
        }
        // The expression after `=` up to the `;`.
        let Some(eq) = chars[j..].iter().take(40).position(|&c| c == '=') else {
            i = j;
            continue;
        };
        let start = j + eq + 1;
        let mut k = start;
        while k < chars.len() && chars[k] != ';' {
            if chars[k] == '"' {
                k = skip_string(chars, k);
            } else {
                k += 1;
            }
        }
        let expr = &chars[start..k.min(chars.len())];
        let simple = !expr.contains(&'{') && !expr.contains(&'\n');
        if !name.is_empty() && simple && offence(expr, &BTreeSet::new()).is_some() {
            names.insert(name);
        }
        i = j;
    }
    names
}

/// Finds the words a view passes to a text call. Skips comments, `#[cfg(test)]` blocks and the
/// definitions of the calls themselves.
fn scan(source: &str) -> Vec<Hit> {
    let chars: Vec<char> = source.chars().collect();
    let locals = literal_locals(&chars);
    let mut hits = Vec::new();
    let mut previous_word = String::new();
    let mut i = 0;
    while i < chars.len() {
        if let Some(end) = skip_comment(&chars, i) {
            i = end;
            continue;
        }
        let c = chars[i];
        if c == '"' {
            i = skip_string(&chars, i);
        } else if c == '\'' {
            i = skip_char(&chars, i);
        } else if c == '#' && chars[i..].iter().take(12).collect::<String>() == "#[cfg(test)]" {
            // The test module that follows is not a view.
            let mut j = i + 12;
            while j < chars.len() && chars[j] != '{' && chars[j] != ';' {
                j += 1;
            }
            i = if chars.get(j) == Some(&'{') {
                skip_group(&chars, j, '{', '}')
            } else {
                j
            };
        } else if c.is_alphabetic() || c == '_' {
            let start = i;
            // A path: idents joined by `::`.
            while i < chars.len() {
                if is_ident(chars[i]) {
                    i += 1;
                } else if chars[i] == ':' && chars.get(i + 1) == Some(&':') {
                    i += 2;
                } else {
                    break;
                }
            }
            let path: String = chars[start..i].iter().collect();
            let after = chars[i..]
                .iter()
                .position(|c| !c.is_whitespace())
                .map(|p| i + p);
            let is_method =
                start > 0 && chars[..start].iter().rev().find(|c| !c.is_whitespace()) == Some(&'.');
            let called = after.is_some_and(|p| chars[p] == '(');
            if TEXT_STRUCTS.contains(&path.as_str())
                && previous_word != "struct"
                && after.is_some_and(|p| chars[p] == '{')
            {
                let open = after.unwrap_or(i);
                for (at, field) in arguments_in(&chars, open, '{', '}') {
                    let text: String = field.iter().collect();
                    let Some((key, value)) = text.split_once(':') else {
                        continue;
                    };
                    if value.starts_with(':') || !TEXT_FIELDS.contains(&key.trim()) {
                        continue;
                    }
                    let value: Vec<char> = value.chars().collect();
                    if let Some(found) = offence(&value, &locals) {
                        hits.push(Hit {
                            line: line_of(&chars, at + key.chars().count() + 1)
                                + value
                                    .iter()
                                    .take_while(|c| c.is_whitespace() && **c == '\n')
                                    .count(),
                            call: format!("{path} {{ {} }}", key.trim()),
                            arg: found,
                        });
                    }
                }
            }
            let flagged = TEXT_CALLS.contains(&path.as_str());
            if called && flagged && previous_word != "fn" {
                let open = after.unwrap_or(i);
                for (at, arg) in arguments(&chars, open) {
                    if let Some(found) = offence(&arg, &locals) {
                        hits.push(Hit {
                            line: line_of(
                                &chars,
                                at + arg.iter().take_while(|c| c.is_whitespace()).count(),
                            ),
                            call: if is_method {
                                format!(".{path}")
                            } else {
                                path.clone()
                            },
                            arg: found,
                        });
                    }
                }
            }
            previous_word = path;
            continue;
        } else {
            i += 1;
        }
        previous_word.clear();
    }
    hits
}

#[test]
fn scanner_flags_a_literal_passed_to_a_text_call() {
    let bad = r#"
        fn v(ui: &Ui, t: &Theme) {
            let a = Text::new("Hello there");
            let b = Button::new(ui.t("home.ok")).tooltip("Tip text");
            let c = muted(t, "Muted words");
            let d = field(
                "Address",
                10.0,
            );
            let e = Text::new(format!("Hello {name}"));
            let f = Button::new(names::JOIN);
            let g = ListRow::new(room).trailing(if on { "Allowed" } else { "" });
            let h = with_label(x, invite_names::ACCEPT);
            let i = muted_dynamic(t, move || "Planted dynamic".to_owned());
            let j = error_dynamic(t, || "Planted error".to_owned());
            let k = marker(glyph, "Planted marker".to_owned(), color);
            let l = with_value(button, "Planted value");
            let m = subdued(t, "Planted subdued".to_owned());
            let n = Choice { name: "Planted choice".to_owned(), label: ui.t("x") };
            let o = ServerIcon { tooltip: "Planted tip".to_owned() };
            let p = Switch::new("Planted switch");
            let q = Radio::new("Planted radio");
            let r = Tab::new("Planted tab");
            let s = RichSpan::new("Planted span");
            let u = TextInput::new("Planted input");
            let w = muted_dynamic_wrapped(t, || "Planted wrapped".to_owned());
            let x = marker_body(t, "Planted body".to_owned());
            let y = wrapping_marker(t, "Planted wrap".to_owned());
            let z = reasoned(t, "Planted reasoned");
        }
    "#;
    let hits = scan(bad);
    let seen: Vec<(usize, &str, &str)> = hits
        .iter()
        .map(|h| (h.line, h.call.as_str(), h.arg.as_str()))
        .collect();
    assert_eq!(
        seen,
        vec![
            (3, "Text::new", "\"Hello there\""),
            (4, ".tooltip", "\"Tip text\""),
            (5, "muted", "\"Muted words\""),
            (7, "field", "\"Address\""),
            (10, "Text::new", "\"Hello {name}\""),
            (11, "Button::new", "names::JOIN"),
            (12, ".trailing", "\"Allowed\""),
            (13, "with_label", "invite_names::ACCEPT"),
            (14, "muted_dynamic", "\"Planted dynamic\""),
            (15, "error_dynamic", "\"Planted error\""),
            (16, "marker", "\"Planted marker\""),
            (17, "with_value", "\"Planted value\""),
            (18, "subdued", "\"Planted subdued\""),
            (19, "Choice { name }", "\"Planted choice\""),
            (20, "ServerIcon { tooltip }", "\"Planted tip\""),
            (21, "Switch::new", "\"Planted switch\""),
            (22, "Radio::new", "\"Planted radio\""),
            (23, "Tab::new", "\"Planted tab\""),
            (24, "RichSpan::new", "\"Planted span\""),
            (25, "TextInput::new", "\"Planted input\""),
            (26, "muted_dynamic_wrapped", "\"Planted wrapped\""),
            (27, "marker_body", "\"Planted body\""),
            (28, "wrapping_marker", "\"Planted wrap\""),
            (29, "reasoned", "\"Planted reasoned\""),
        ]
    );
}

#[test]
fn scanner_flags_wrapped_literals_closures_with_parameters_and_locals() {
    let bad = r#"
        fn v(ui: &Ui, t: &Theme) {
            let a = Text::new(String::from("Wrapped words"));
            let b = Text::new(Cow::from("Cow words"));
            let c = ListRow::new(room).label(Some("Optional words"));
            let d = muted_dynamic(t, move |row| "Closure words".to_owned());
            let e = Text::dynamic(|| "Dynamic words".to_owned());
            let shown = "Local words";
            let f = Text::new(shown);
            let mut again = "Mutable words".to_owned();
            let g = muted(t, &again);
            let h = Text::new(Cow::Borrowed("Borrowed words"));
        }
    "#;
    let seen: Vec<(usize, String)> = scan(bad).into_iter().map(|h| (h.line, h.arg)).collect();
    assert_eq!(
        seen,
        vec![
            (3, "\"Wrapped words\"".to_owned()),
            (4, "\"Cow words\"".to_owned()),
            (5, "\"Optional words\"".to_owned()),
            (6, "\"Closure words\"".to_owned()),
            (7, "\"Dynamic words\"".to_owned()),
            (9, "the local shown".to_owned()),
            (11, "the local again".to_owned()),
            (12, "\"Borrowed words\"".to_owned()),
        ]
    );
}

#[test]
fn scanner_allows_wrapped_ids_and_locals_that_hold_no_words() {
    let ok = r#"
        fn v(ui: &Ui, t: &Theme, name: String) {
            let id = ui.t("home.ok");
            let a = Text::new(id);
            let b = Text::new(String::from(name));
            let c = ListRow::new(room).label(Some(ui.t("x")));
            let d = muted_dynamic(t, move |row| ui.t("y"));
            let key = "lock/switch";
            let e = ui.kept_ref(key);
        }
    "#;
    assert_eq!(scan(ok), vec![]);
}

#[test]
fn scanner_allows_the_catalog_and_non_text() {
    let ok = r#"
        // Text::new("a comment")
        /* Button::new("a block comment") */
        fn label(x: u32) {}
        fn v(ui: &Ui, t: &Theme, name: String) {
            let s = "Text::new(\"in a string\")";
            let a = Text::new(ui.t("home.ok"));
            let b = Button::new(ui.f("home.join_named", &[("room", &name)])).display(ui.t("home.join"));
            let c = muted(t, ui.n("call.people", 2, &[]));
            let d = with_label(x, format!("{title}, {label}"));
            let e = ListRow::new(name.clone()).trailing("").value(String::new());
            let f = Text::new(ui.t(if on { "call.unmute" } else { "call.mute" }));
            let g = Text::new("\u{2026}");
            let h = ui.kept_ref("lock/switch");
            let i = Button::new(ui.t("x")).on_click(move || done("Not a text call"));
        }
        #[cfg(test)]
        mod tests {
            fn t() { Text::new("tests may use literals"); }
        }
    "#;
    assert_eq!(scan(ok), vec![]);
}

#[test]
fn view_files_pass_no_words_to_text_calls() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/views");
    let mut checked = 0;
    let mut offenders = Vec::new();
    for entry in std::fs::read_dir(&dir).expect("src/views exists") {
        let path = entry.expect("dir entry").path();
        if path.extension().is_some_and(|e| e == "rs") {
            checked += 1;
            let source = std::fs::read_to_string(&path).expect("readable view file");
            for hit in scan(&source) {
                offenders.push(format!(
                    "{}:{}: {} gets {}",
                    path.display(),
                    hit.line,
                    hit.call,
                    hit.arg
                ));
            }
        }
    }
    assert!(checked >= 8, "expected the view files, found {checked}");
    assert!(
        offenders.is_empty(),
        "words that belong in locales/en.toml and de.toml:\n{}",
        offenders.join("\n")
    );
}
