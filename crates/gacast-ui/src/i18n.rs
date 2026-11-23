//! Languages: the two message files, the choice of language and the lookup.
//!
//! The messages live in `locales/en.toml` and `locales/de.toml`, one flat table of
//! `id = "text"` each, embedded in the binary. English is the fallback. Placeholders are
//! named (`{name}`, `{count}`). An id with `.one` and `.other` is a plural: the helper picks
//! `.one` for exactly 1 and `.other` for every other count, which is right for both languages.

use std::collections::BTreeMap;
use std::fmt::Display;
use std::sync::OnceLock;

use gacast_core::{Arg, Message};
use schnellui::localization::{Catalog, Locale};

const EN: &str = include_str!("../locales/en.toml");
const DE: &str = include_str!("../locales/de.toml");

/// The language the user chose. `System` follows the operating system.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Language {
    #[default]
    System,
    En,
    De,
}

impl Language {
    /// Every choice, in the order of the radio list.
    pub const ALL: [Language; 3] = [Language::System, Language::En, Language::De];

    /// The word stored under `ui.language`.
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            Language::System => "system",
            Language::En => "en",
            Language::De => "de",
        }
    }

    /// The choice a stored word names. Anything else is `None`.
    #[must_use]
    pub fn from_code(code: &str) -> Option<Language> {
        match code.trim().to_ascii_lowercase().as_str() {
            "system" => Some(Language::System),
            "en" => Some(Language::En),
            "de" => Some(Language::De),
            _ => None,
        }
    }
}

fn en() -> Locale {
    Locale::parse("en").expect("en parses")
}

fn de() -> Locale {
    Locale::parse("de").expect("de parses")
}

/// The language that applies: the chosen one, or for `System` the operating system's
/// (`system`, as the OS writes it) negotiated against en and de, with en as the fallback.
#[must_use]
pub fn resolve(language: Language, system: Option<&str>) -> Locale {
    match language {
        Language::En => en(),
        Language::De => de(),
        Language::System => {
            let requested: Vec<Locale> = system.and_then(Locale::parse).into_iter().collect();
            Locale::negotiate(&requested, &[en(), de()], &en())
        }
    }
}

/// Adds the strings of one file to `out`. Dotted keys of the file nest as tables in TOML, so
/// the walk joins them back into one id.
fn flatten(prefix: &str, value: &toml::Value, out: &mut BTreeMap<String, String>) {
    match value {
        toml::Value::String(text) => {
            out.insert(prefix.to_owned(), text.clone());
        }
        toml::Value::Table(table) => {
            for (key, value) in table {
                let id = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{prefix}.{key}")
                };
                flatten(&id, value, out);
            }
        }
        other => panic!("locale file: {prefix} is {other}, not text"),
    }
}

fn parse(source: &str) -> BTreeMap<String, String> {
    let table: toml::Table = source.parse().expect("a locale file is valid TOML");
    let mut out = BTreeMap::new();
    flatten("", &toml::Value::Table(table), &mut out);
    out
}

/// Every id and text of one language's file. For the completeness test.
#[doc(hidden)]
#[must_use]
pub fn messages(language: Language) -> BTreeMap<String, String> {
    parse(match language {
        Language::De => DE,
        Language::En | Language::System => EN,
    })
}

fn catalog() -> &'static Catalog {
    static CATALOG: OnceLock<Catalog> = OnceLock::new();
    CATALOG.get_or_init(|| {
        let mut catalog = Catalog::new(en());
        for (locale, source) in [(en(), EN), (de(), DE)] {
            for (id, text) in parse(source) {
                catalog.insert(locale.clone(), id, text);
            }
        }
        catalog
    })
}

/// A message, looked up in `locale`. A missing id reads as the id, so it shows up.
pub(crate) fn text(locale: &Locale, id: &str) -> String {
    catalog()
        .localizer(std::slice::from_ref(locale))
        .text(id)
        .into_owned()
}

/// A message with its named placeholders filled.
pub(crate) fn format(locale: &Locale, id: &str, args: &[(&str, &dyn Display)]) -> String {
    catalog()
        .localizer(std::slice::from_ref(locale))
        .format(id, args)
}

/// A plural message: `<id>.one` for a count of 1, `<id>.other` otherwise. `{count}` is filled
/// in beside `args`.
pub(crate) fn plural(
    locale: &Locale,
    id: &str,
    count: u64,
    args: &[(&str, &dyn Display)],
) -> String {
    let form = if count == 1 { "one" } else { "other" };
    let shown = crate::format::count(count, crate::format::DateStyle::of(locale));
    let mut all: Vec<(&str, &dyn Display)> = args.to_vec();
    all.push(("count", &shown));
    format(locale, &format!("{id}.{form}"), &all)
}

/// A typed message of core, the adapters or the app, in `locale`. Text arguments go in as they
/// are (names and external error text are never translated), message arguments are translated
/// first, and a message with a `count` argument is a plural when the file has `<id>.one`.
#[must_use]
pub fn render(locale: &Locale, message: &Message) -> String {
    let id = message.id();
    if id == "err.external"
        && let Some((_, Arg::Text(raw))) = message.args().iter().find(|(name, _)| *name == "error")
        && let Some(plain) = plain_server_error(locale, raw)
    {
        return plain;
    }
    let mut count = None;
    let mut values: Vec<(&str, String)> = Vec::new();
    for (name, arg) in message.args() {
        match arg {
            Arg::Text(text) => values.push((name, text.clone())),
            Arg::Count(n) => {
                if *name == "count" {
                    count = Some(*n);
                }
                values.push((name, n.to_string()));
            }
            Arg::Message(inner) => values.push((name, render(locale, inner))),
        }
    }
    let args: Vec<(&str, &dyn Display)> = values
        .iter()
        .map(|(n, v)| (*n, v as &dyn Display))
        .collect();
    let one = format!("{id}.one");
    match count {
        Some(n) if text(locale, &one) != one => {
            let rest: Vec<(&str, &dyn Display)> = args
                .iter()
                .filter(|(name, _)| *name != "count")
                .copied()
                .collect();
            plural(locale, id, n, &rest)
        }
        _ => format(locale, id, &args),
    }
}

/// A server's error in plain words, or `None` when `raw` carries no Matrix error code this
/// window knows. The code itself (`M_FORBIDDEN`) is for developers: the user reads what it
/// means, then what the server said in its own words when it said more than the code.
///
/// Takes `[403 / M_FORBIDDEN] words`, `M_FORBIDDEN: words` and a bare `M_FORBIDDEN`.
fn plain_server_error(locale: &Locale, raw: &str) -> Option<String> {
    let (code, said) = server_code(raw)?;
    let key = format!("err.code.{code}");
    let plain = text(locale, &key);
    let plain = if plain == key {
        text(locale, "err.code.fallback")
    } else {
        plain
    };
    if said.is_empty() || said.eq_ignore_ascii_case(code) {
        Some(plain)
    } else {
        Some(format(
            locale,
            "err.code.said",
            &[("plain", &plain), ("said", &said)],
        ))
    }
}

/// A server's refusal in two parts: what it means in plain words, and what the server said in
/// its own words when it said more than its code. `None` for a message that is no server
/// error with a Matrix code. A dialog whose title already says what failed shows the two on
/// lines of their own instead of one run-on sentence.
#[must_use]
pub fn server_error_parts(
    locale: &Locale,
    message: &gacast_core::Message,
) -> Option<(String, Option<String>)> {
    if message.id() != "err.external" {
        return None;
    }
    let raw = message.args().iter().find_map(|(name, arg)| match arg {
        Arg::Text(raw) if *name == "error" => Some(raw),
        _ => None,
    })?;
    let (code, said) = server_code(raw)?;
    let key = format!("err.code.{code}");
    let plain = text(locale, &key);
    let plain = if plain == key {
        text(locale, "err.code.fallback")
    } else {
        plain
    };
    let said = (!said.is_empty() && !said.eq_ignore_ascii_case(code)).then(|| said.to_owned());
    Some((plain, said))
}

/// Server codes that give the same answer however often the user asks again.
const FINAL_CODES: [&str; 3] = ["M_FORBIDDEN", "M_UNRECOGNIZED", "M_GUEST_ACCESS_FORBIDDEN"];

/// Whether asking again gets the same refusal: the user may not do it, or the server does
/// not do it at all. A dialog then offers no filled retry.
#[must_use]
pub fn final_refusal(message: &gacast_core::Message) -> bool {
    if message.id() == "err.forbidden" {
        return true;
    }
    message.args().iter().any(|(_, arg)| match arg {
        gacast_core::Arg::Text(raw) => {
            server_code(raw).is_some_and(|(code, _)| FINAL_CODES.contains(&code))
        }
        gacast_core::Arg::Message(inner) => final_refusal(inner),
        gacast_core::Arg::Count(_) => false,
    })
}

/// The Matrix error code in `raw` and what the server said beside it.
fn server_code(raw: &str) -> Option<(&str, &str)> {
    let raw = raw.trim();
    let (code, said) = if let Some(rest) = raw.strip_prefix('[') {
        let (inside, said) = rest.split_once(']')?;
        let code = inside
            .rsplit(['/', ' '])
            .find(|part| part.starts_with("M_"))?;
        (code.trim(), said.trim())
    } else if raw.starts_with("M_") {
        match raw.split_once(':') {
            Some((code, said)) => (code.trim(), said.trim()),
            None => (raw, ""),
        }
    } else {
        return None;
    };
    if !code.bytes().all(|b| b.is_ascii_uppercase() || b == b'_') {
        return None;
    }
    Some((code, said))
}

/// A typed message in the window's language: the chosen one, or for `System` the OS language
/// `system` negotiated against en and de.
#[must_use]
pub fn render_in(language: Language, system: Option<&str>, message: &Message) -> String {
    render(&resolve(language, system), message)
}

/// The placeholders of a message: the names between single braces. Doubled braces are text.
#[doc(hidden)]
#[must_use]
pub fn placeholders(message: &str) -> Vec<String> {
    let mut names = Vec::new();
    let bytes = message.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'{' if bytes.get(index + 1) == Some(&b'{') => index += 2,
            b'}' if bytes.get(index + 1) == Some(&b'}') => index += 2,
            b'{' => match message[index + 1..].find('}') {
                Some(end) => {
                    names.push(message[index + 1..index + 1 + end].to_owned());
                    index += end + 2;
                }
                None => index += 1,
            },
            _ => index += 1,
        }
    }
    names.sort();
    names.dedup();
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_negotiates_the_os_language() {
        assert_eq!(resolve(Language::System, Some("de_DE.UTF-8")), de());
        assert_eq!(resolve(Language::System, Some("de-AT")), de());
        assert_eq!(resolve(Language::System, Some("fr")), en());
        assert_eq!(resolve(Language::System, Some("fr_FR.UTF-8")), en());
        assert_eq!(resolve(Language::System, Some("C")), en());
        assert_eq!(resolve(Language::System, None), en());
        assert_eq!(resolve(Language::De, Some("fr")), de());
        assert_eq!(resolve(Language::En, Some("de")), en());
    }

    #[test]
    fn language_codes_round_trip() {
        for language in Language::ALL {
            assert_eq!(Language::from_code(language.code()), Some(language));
        }
        assert_eq!(Language::from_code("fr"), None);
        assert_eq!(Language::from_code(" DE "), Some(Language::De));
    }

    #[test]
    fn plurals_pick_one_for_exactly_one() {
        let l = en();
        assert_eq!(
            plural(&l, "rail.homeserver_unread", 1, &[("host", &"h")]),
            "Homeserver h, 1 new notification"
        );
        assert_eq!(
            plural(&l, "rail.homeserver_unread", 3, &[("host", &"h")]),
            "Homeserver h, 3 new notifications"
        );
        assert_eq!(
            plural(&de(), "rail.homeserver_unread", 1, &[("host", &"h")]),
            "Homeserver h, 1 neue Benachrichtigung"
        );
        assert_eq!(
            plural(&de(), "rail.homeserver_unread", 0, &[("host", &"h")]),
            "Homeserver h, 0 neue Benachrichtigungen"
        );
    }

    #[test]
    fn placeholders_are_the_names_in_single_braces() {
        assert_eq!(placeholders("a {x} b {y} {x} {{z}}"), ["x", "y"]);
        assert!(placeholders("none").is_empty());
    }
}
