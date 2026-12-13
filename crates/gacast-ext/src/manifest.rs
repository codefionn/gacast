//! `extension.toml`: what an extension is and which capabilities it asks for.

use {
    gacast_core::{Capability, Message},
    serde::Deserialize,
    std::path::{Component, Path},
};

/// The file name of the manifest inside an extension directory.
pub const MANIFEST_FILE: &str = "extension.toml";
/// The extension API this host speaks.
pub const API_VERSION: i64 = 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    /// The Lua file the host runs at start, relative to the extension directory.
    pub entry: String,
    /// The requested capabilities, in manifest order, without duplicates.
    pub capabilities: Vec<Capability>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Raw {
    id: String,
    name: String,
    version: String,
    #[serde(default)]
    description: String,
    api: i64,
    #[serde(default = "default_entry")]
    entry: String,
    #[serde(default)]
    capabilities: Vec<String>,
}

fn default_entry() -> String {
    "main.lua".to_owned()
}

/// Whether `c` is a control or Unicode bidirectional override/isolate character that could
/// spoof UI text or forge log lines.
pub(crate) fn is_unsafe_display_char(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
        )
}

fn is_windows_reserved(id: &str) -> bool {
    let stem = id.split('.').next().unwrap_or("");
    matches!(
        stem,
        "con"
            | "prn"
            | "aux"
            | "nul"
            | "com1"
            | "com2"
            | "com3"
            | "com4"
            | "com5"
            | "com6"
            | "com7"
            | "com8"
            | "com9"
            | "lpt1"
            | "lpt2"
            | "lpt3"
            | "lpt4"
            | "lpt5"
            | "lpt6"
            | "lpt7"
            | "lpt8"
            | "lpt9"
    )
}

impl Manifest {
    /// Parses and validates a manifest. The error is an `ext.invalid.*` message that says what
    /// is wrong, with the raw parser text as its `error` argument.
    pub fn parse(text: &str) -> Result<Self, Message> {
        let raw: Raw = toml::from_str(text)
            .map_err(|e| Message::with_error("ext.invalid.parse", e.message()))?;
        check_id(&raw.id)?;
        if raw.name.trim().is_empty()
            || raw.name.chars().count() > 100
            || raw.name.chars().any(is_unsafe_display_char)
        {
            return Err(Message::new("ext.invalid.name"));
        }
        if raw.version.len() > 64 {
            return Err(
                Message::with_error("ext.invalid.version", "version string is too long")
                    .with("version", crate::vm::truncate(&raw.version, 64)),
            );
        }
        semver::Version::parse(&raw.version).map_err(|e| {
            Message::with_error("ext.invalid.version", e).with("version", raw.version.as_str())
        })?;
        if raw.description.chars().count() > 500
            || raw.description.chars().any(|c| {
                (c.is_control() && c != '\n' && c != '\t')
                    || matches!(
                        c,
                        '\u{061C}'
                            | '\u{200E}'
                            | '\u{200F}'
                            | '\u{202A}'..='\u{202E}'
                            | '\u{2066}'..='\u{2069}'
                    )
            })
        {
            return Err(Message::new("ext.invalid.description"));
        }
        if raw.api != API_VERSION {
            return Err(Message::new("ext.invalid.api")
                .with("api", raw.api.to_string())
                .with("supported", API_VERSION.to_string()));
        }
        check_entry(&raw.entry)?;
        let mut capabilities = Vec::new();
        for name in &raw.capabilities {
            let cap = Capability::parse(name).ok_or_else(|| {
                Message::new("ext.invalid.capability_unknown").with("name", name.as_str())
            })?;
            if capabilities.contains(&cap) {
                return Err(
                    Message::new("ext.invalid.capability_twice").with("name", name.as_str())
                );
            }
            capabilities.push(cap);
        }
        Ok(Self {
            id: raw.id,
            name: raw.name,
            version: raw.version,
            description: raw.description,
            entry: raw.entry,
            capabilities,
        })
    }
}

/// Lowercase reverse-DNS: `[a-z0-9.-]`, 3 to 64 characters, starting and ending with a letter
/// or digit, with no empty label (so no `..`). The id names a directory and a database file.
pub fn check_id(id: &str) -> Result<(), Message> {
    if !(3..=64).contains(&id.len()) {
        return Err(Message::new("ext.invalid.id_length"));
    }
    if !id
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-')
    {
        return Err(Message::new("ext.invalid.id_chars"));
    }
    let edge = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    if !edge(id.as_bytes()[0])
        || !edge(id.as_bytes()[id.len() - 1])
        || id.contains("..")
        || is_windows_reserved(id)
    {
        return Err(Message::new("ext.invalid.id_edges"));
    }
    Ok(())
}

fn check_entry(entry: &str) -> Result<(), Message> {
    let path = Path::new(entry);
    let plain = !entry.is_empty()
        && path.components().all(|c| matches!(c, Component::Normal(_)))
        && path.extension().is_some_and(|e| e == "lua");
    if plain {
        Ok(())
    } else {
        Err(Message::new("ext.invalid.entry").with("entry", entry))
    }
}
