//! Typed messages. Core, the adapters, the app, the platform and the extension host never build a sentence: they
//! name a message id and hand over arguments, and the UI says it in the language of the window.
//!
//! These tests read the sources of those crates, so a sentence cannot slip back in, and
//! render typed messages in both languages.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use gacast_core::{Message, idle_message};
use gacast_ui::i18n::{Language, messages, render_in};

const CRATES: [&str; 5] = [
    "gacast-core",
    "gacast-app",
    "gacast-matrix",
    "gacast-platform",
    "gacast-ext",
];

fn crates_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates dir")
        .to_owned()
}

/// Every `.rs` file under `src` of those crates, without the test modules in sibling files.
fn sources() -> Vec<(PathBuf, String)> {
    let mut out = Vec::new();
    for name in CRATES {
        let mut stack = vec![crates_dir().join(name).join("src")];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).expect("readable dir") {
                let path = entry.expect("entry").path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.extension().is_some_and(|e| e == "rs")
                    && !path
                        .file_name()
                        .is_some_and(|f| f.to_string_lossy().ends_with("_tests.rs"))
                {
                    let text = std::fs::read_to_string(&path).expect("readable source");
                    // What follows `#[cfg(test)]` is test code.
                    let code = match text.find("#[cfg(test)]") {
                        Some(at) => text[..at].to_owned(),
                        None => text,
                    };
                    out.push((path, code));
                }
            }
        }
    }
    out
}

/// The string literals of one line, without escapes resolved.
fn literals(line: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = line;
    while let Some(start) = rest.find('"') {
        let after = &rest[start + 1..];
        let mut end = None;
        let mut escaped = false;
        for (at, c) in after.char_indices() {
            match c {
                '\\' if !escaped => escaped = true,
                '"' if !escaped => {
                    end = Some(at);
                    break;
                }
                _ => escaped = false,
            }
        }
        let Some(end) = end else { break };
        out.push(&after[..end]);
        rest = &after[end + 1..];
    }
    out
}

fn looks_like_an_id(text: &str, tops: &BTreeSet<&str>) -> bool {
    let mut parts = text.split('.');
    let Some(top) = parts.next() else {
        return false;
    };
    tops.contains(top)
        && text.contains('.')
        && text.split('.').all(|p| {
            !p.is_empty()
                && p.chars()
                    .all(|c| c.is_ascii_lowercase() || c == '_' || c.is_ascii_digit())
        })
}

/// Every message id a typed message names in those crates is in both files.
#[test]
fn every_id_the_other_crates_name_is_in_both_files_and_says_its_error() {
    let en = messages(Language::En);
    let de = messages(Language::De);
    let tops: BTreeSet<&str> = [
        "err", "app", "label", "lock", "verify", "video", "call", "denoise", "trust", "timeline",
        "ext", "sync", "login",
    ]
    .into();
    let mut missing = Vec::new();
    let mut found = 0;
    for (path, code) in sources() {
        for line in code.lines() {
            if line.trim_start().starts_with("//") {
                continue;
            }
            for lit in literals(line) {
                if !looks_like_an_id(lit, &tops) {
                    continue;
                }
                found += 1;
                let known = |t: &std::collections::BTreeMap<String, String>| {
                    t.contains_key(lit) || t.contains_key(&format!("{lit}.one"))
                };
                if !known(&en) || !known(&de) {
                    missing.push(format!("{}: {lit}", path.display()));
                }
                // An id built with the raw text of an external error must have a place for it.
                if line.contains(&format!("with_error(\"{lit}\"")) {
                    let has = |t: &std::collections::BTreeMap<String, String>| {
                        t.get(lit).is_some_and(|m| m.contains("{error}"))
                    };
                    if !has(&en) || !has(&de) {
                        missing.push(format!("{}: {lit} has no {{error}}", path.display()));
                    }
                }
            }
        }
    }
    assert!(
        found > 100,
        "the scan found only {found} ids: is it reading the sources?"
    );
    assert!(
        missing.is_empty(),
        "ids with no text:\n{}",
        missing.join("\n")
    );
}

/// Literals that start like a sentence and are not user text: the wire text of a Matrix
/// event, device names, the names of products, and capture backends' own detail text.
/// The capture backends' error text is detail for the log. The app shows it only as the `error`
/// argument of its own translated sentence (`video.camera_refused` and the like), and the
/// device and screen names there are names the OS gives, like a room name.
/// The hardening report and its step details go only to the log at startup (gacast's main.rs).
const RAW_DETAIL_DIRS: &[&str] = &[
    "gacast-platform/src/capture/",
    "gacast-platform/src/harden/",
];

const NOT_USER_TEXT: &[&str] = &[
    // The reason of an m.key.verification.cancel event, which the other client reads.
    "Another verification is already open",
    // The fallback text of an MSC3381 poll end event, which other clients read.
    "The poll has ended.",
    // The names of the secret stores, which are the products' own names.
    "Windows Credential Manager",
    "Secret Service",
];

/// Whether `lit` reads like an English sentence in lower case: at least three words made of
/// lower case letters, such as "could not open its database: {e}".
fn lowercase_sentence(lit: &str) -> bool {
    lit.split_whitespace()
        .filter(|w| {
            let word = w.trim_matches(|c: char| !c.is_ascii_alphabetic());
            word.len() >= 2
                && word == w.trim_end_matches([':', ',', '.'])
                && word.chars().all(|c| c.is_ascii_lowercase())
        })
        .count()
        >= 3
}

/// Lower case literals that are not user text, by file and part of the literal: the wire text
/// of Matrix and the details of errors that the log keeps, and that the app only ever shows as
/// the `error` argument of a translated sentence.
const LOWERCASE_NOT_USER_TEXT: &[(&str, &str)] = &[
    // The detail of an id that does not parse. The window asks for a user id and says so itself.
    ("gacast-core/src/id.rs", "id must start with"),
    // Part of a log line.
    ("gacast-matrix/src/service.rs", "it came back"),
    // The log book's line about a panic.
    ("gacast-app/src/logbook.rs", "an unnamed thread"),
    ("gacast-app/src/logbook.rs", "panic on {thread}"),
    // Notifier errors: logged, never shown.
    ("gacast-platform/src/notify.rs", "notifications are off"),
    (
        "gacast-platform/src/notify/linux.rs",
        "no notification service",
    ),
    ("gacast-platform/src/notify/macos.rs", "app bundle"),
    // What a failed push rule change logs.
    ("gacast-matrix/src/push_rules.rs", "notification mode"),
    // The Display of a library error: logged, and shown only as the `error` argument.
    (
        "gacast-platform/src/browser.rs",
        "only http, https and mailto",
    ),
    (
        "gacast-platform/src/browser/linux.rs",
        "could not start xdg-open",
    ),
    ("gacast-platform/src/browser/macos.rs", "not a valid URL"),
    ("gacast-platform/src/browser/macos.rs", "no app opened"),
    (
        "gacast-platform/src/browser/windows.rs",
        "the shell could not open",
    ),
    ("gacast-platform/src/verify.rs", "the check was cancelled"),
    ("gacast-platform/src/verify.rs", "it did not match"),
    (
        "gacast-platform/src/secret.rs",
        "probe value did not read back",
    ),
    // The detail of an import that found no dialog: the window shows it as the `error` argument
    // of `app.layout_pick`.
    (
        "gacast-platform/src/picker.rs",
        "no file dialog gacast can open",
    ),
    ("gacast-platform/src/kdf.rs", "invalid kdf params"),
    ("gacast-platform/src/kdf.rs", "bad or missing"),
    // Bounds checks on stored data. The window shows each as the `error` (or `status`) argument
    // of a typed message, like the Display of a library error.
    ("gacast-platform/src/kdf.rs", "kdf parameters exceed"),
    (
        "gacast-platform/src/verify.rs",
        "unsupported hash algorithm",
    ),
    ("gacast-platform/src/verify.rs", "hash parameters exceed"),
    ("gacast-app/src/engine/export.rs", "not a regular file"),
    ("gacast-matrix/src/login.rs", "insecure revocation endpoint"),
    ("gacast-matrix/src/chat.rs", "media exceeds maximum"),
    ("gacast-matrix/src/service.rs", "invalid session store name"),
    // AppleScript source that osascript runs, not text anyone reads.
    ("gacast-platform/src/picker.rs", "on run argv"),
    // Why Windows will not tell of new default audio devices: logged, never shown.
    (
        "gacast-platform/src/audio/windows.rs",
        "register for device changes",
    ),
    // The errors of the Lua API. The extension author reads them: they come back to the script
    // as a Lua error, and reach the user only as the `error` argument of `ext.stop.errors`. Each
    // one is named, so a new lower case sentence in these files (a stop reason, which must be a
    // typed message) is still found.
    (
        "gacast-ext/src/sandbox.rs",
        "standard input is not available",
    ),
    ("gacast-ext/src/sandbox.rs", "path is not UTF-8"),
    (
        "gacast-ext/src/sandbox.rs",
        "only relative paths are available",
    ),
    (
        "gacast-ext/src/sandbox.rs",
        "path leaves the extension directory",
    ),
    ("gacast-ext/src/sandbox.rs", "only .lua files are available"),
    ("gacast-ext/src/sandbox.rs", "source file is too large"),
    (
        "gacast-ext/src/sandbox.rs",
        "binary chunks are not available",
    ),
    ("gacast-ext/src/sandbox.rs", "module name is not UTF-8"),
    ("gacast-ext/src/sandbox.rs", "invalid module name"),
    ("gacast-ext/src/vm.rs", "extension state is gone"),
    ("gacast-ext/src/vm.rs", "extension is stopped"),
    ("gacast-ext/src/vm.rs", "handlers may be registered"),
    ("gacast-ext/src/vm.rs", "reader function must return"),
    ("gacast-ext/src/vm.rs", "chunk is too large"),
    ("gacast-ext/src/manifest.rs", "version string is too long"),
    ("gacast-ext/src/host.rs", "previous extension instance"),
    ("gacast-ext/src/vm.rs", "gacast.on needs a function"),
    ("gacast-ext/src/vm.rs", "cannot handle event"),
    ("gacast-ext/src/vm.rs", "calls.active: room"),
    ("gacast-ext/src/vm.rs", "messages.send: room"),
    ("gacast-ext/src/vm.rs", "the message is empty"),
    ("gacast-ext/src/vm.rs", "the message is longer than"),
    ("gacast-ext/src/vm.rs", "rate limit, at most"),
    ("gacast-ext/src/vm.rs", "panel.set needs an items table"),
    ("gacast-ext/src/vm.rs", "a panel has at most"),
    ("gacast-ext/src/vm.rs", "panel item {i} must be a table"),
    ("gacast-ext/src/vm.rs", "button id is empty"),
    ("gacast-ext/src/vm.rs", "unknown panel item kind"),
    ("gacast-ext/src/vm.rs", "panel updates per call"),
    ("gacast-ext/src/vm.rs", "storage is not available"),
    ("gacast-ext/src/storage.rs", "value is larger than"),
    ("gacast-ext/src/storage.rs", "storage is full"),
    ("gacast-ext/src/storage.rs", "key is empty"),
    ("gacast-ext/src/storage.rs", "key is longer than"),
];

/// No sentence is built in core, the adapters, the app or the platform. A literal that begins
/// with a capital and a word, and has a space, is a sentence. Log lines, panics, assertions
/// and attributes are not user text.
///
/// The same check as a command, for the commit message:
/// `rg -n '"[A-Z][a-z]+[ ,.][^"]*"' crates/gacast-{core,app,matrix,platform}/src`
/// minus the lines that log, panic, assert or sit in a test module.
#[test]
fn no_user_visible_english_sentence_is_built_outside_the_ui() {
    let mut hits = Vec::new();
    for (path, code) in sources() {
        let shown = path.to_string_lossy().replace('\\', "/");
        if RAW_DETAIL_DIRS.iter().any(|d| shown.contains(d)) {
            continue;
        }
        let lines: Vec<&str> = code.lines().collect();
        for (n, line) in lines.iter().copied().enumerate() {
            let trimmed = line.trim_start();
            if trimmed.starts_with("//") {
                continue;
            }
            // A macro call that spans lines opens one or two lines above its text.
            let above = lines[n.saturating_sub(2)..n].join("\n");
            let quiet = [
                "tracing::",
                "log::",
                "debug!",
                "info!",
                "warn!",
                "error!",
                "trace!",
                "expect(",
                "panic!",
                "assert",
                "unreachable",
                "#[",
                "env::var",
                "include_str",
            ];
            if quiet.iter().any(|q| line.contains(q) || above.contains(q)) {
                continue;
            }
            for lit in literals(line) {
                let mut chars = lit.chars();
                let (Some(first), Some(second)) = (chars.next(), chars.next()) else {
                    continue;
                };
                let sentence = first.is_ascii_uppercase()
                    && second.is_ascii_lowercase()
                    && lit.contains(' ')
                    && !lit.starts_with("HTTP");
                if sentence && !NOT_USER_TEXT.contains(&lit) {
                    hits.push(format!("{}:{}: {lit}", path.display(), n + 1));
                }
                // The same for a sentence in lower case ("could not open its database: {e}"):
                // three or more words of lower case letters.
                if first.is_ascii_lowercase()
                    && lowercase_sentence(lit)
                    && !LOWERCASE_NOT_USER_TEXT
                        .iter()
                        .any(|(file, text)| shown.ends_with(file) && lit.contains(text))
                {
                    hits.push(format!("{}:{}: {lit}", path.display(), n + 1));
                }
            }
        }
    }
    assert!(
        hits.is_empty(),
        "English text outside gacast-ui:\n{}",
        hits.join("\n")
    );
}

fn say(language: Language, message: &Message) -> String {
    render_in(language, None, message)
}

#[test]
fn a_message_is_said_in_the_language_of_the_window() {
    let m = Message::new("err.bad_credentials");
    assert_eq!(say(Language::En, &m), "Invalid username or password");
    assert_eq!(
        say(Language::De, &m),
        "Benutzername oder Passwort ist falsch"
    );
}

#[test]
fn arguments_fill_the_placeholders_and_names_are_never_translated() {
    let m = Message::new("app.wrong_passphrase").with("user", "@anna:example.org");
    assert_eq!(
        say(Language::En, &m),
        "Wrong passphrase for @anna:example.org. The data stays locked."
    );
    assert_eq!(
        say(Language::De, &m),
        "Falsche Passphrase für @anna:example.org. Die Daten bleiben gesperrt."
    );
}

#[test]
fn raw_external_text_sits_inside_the_translated_sentence_untouched() {
    let m = Message::with_error("video.camera_refused", "camera access was denied");
    assert_eq!(
        say(Language::En, &m),
        "Camera access was refused: camera access was denied"
    );
    assert_eq!(
        say(Language::De, &m),
        "Der Kamerazugriff wurde verweigert: camera access was denied"
    );
}

#[test]
fn a_message_can_carry_a_message_and_it_is_translated_with_it() {
    let m = Message::new("lock.mismatch").with("method", Message::new("lock.method.fingerprint"));
    assert_eq!(
        say(Language::En, &m),
        "Fingerprint did not match. Press Unlock to try again."
    );
    assert_eq!(
        say(Language::De, &m),
        "Fingerabdruck stimmt nicht überein. Drücke auf Entsperren, um es noch einmal zu versuchen."
    );
}

#[test]
fn a_count_picks_the_singular_or_the_plural() {
    for (minutes, en, de) in [
        (0, "Never", "Nie"),
        (1, "After 1 minute", "Nach 1 Minute"),
        (5, "After 5 minutes", "Nach 5 Minuten"),
        (60, "After 1 hour", "Nach 1 Stunde"),
        (120, "After 2 hours", "Nach 2 Stunden"),
    ] {
        assert_eq!(say(Language::En, &idle_message(minutes)), en, "{minutes}");
        assert_eq!(say(Language::De, &idle_message(minutes)), de, "{minutes}");
    }
}

#[test]
fn the_system_language_decides_for_system() {
    let m = Message::new("err.not_signed_in");
    assert_eq!(
        render_in(Language::System, Some("de_DE.UTF-8"), &m),
        "Du bist nicht angemeldet"
    );
    assert_eq!(
        render_in(Language::System, Some("fr_FR.UTF-8"), &m),
        "You are not signed in"
    );
}

/// Every id these crates name has a German text that differs from the English one, unless
/// the text is the same in both on purpose (a name, a placeholder alone).
#[test]
fn german_texts_are_translated_not_copied() {
    let en = messages(Language::En);
    let de = messages(Language::De);
    let same: Vec<&String> = en
        .iter()
        .filter(|(id, text)| {
            let top = id.split('.').next().unwrap_or_default();
            ["err", "app", "verify", "trust", "video"].contains(&top)
                && de[*id] == **text
                && !text.starts_with('{')
        })
        .map(|(id, _)| id)
        .collect();
    assert!(same.is_empty(), "German text equals English for: {same:?}");
}

#[test]
fn a_lower_case_sentence_is_found_and_ids_and_short_words_are_not() {
    assert!(lowercase_sentence("could not open its database: {e}"));
    assert!(lowercase_sentence("too many downloads with the same name"));
    assert!(!lowercase_sentence("lock.os_reason"));
    assert!(!lowercase_sentence("took longer"));
    assert!(!lowercase_sentence("gacast-{user}-{stamp}.json"));
    assert!(!lowercase_sentence("{a} {b} {c}"));
}
