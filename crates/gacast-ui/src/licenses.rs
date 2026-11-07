//! The inventory behind the Licenses card of profile settings: every library gacast links,
//! with the license its crate declares, and the three parts that are not a library: gacast
//! itself, the Rust toolchain and the denoise model.
//!
//! `licenses/libraries.toml` is the inventory. It is generated from `cargo metadata` and
//! checked into the repository, so the license a build ships is reviewable. The test that
//! keeps it true, `tests/licenses.rs`, compares it with the dependency graph the `gacast`
//! binary is built from and fails when they part ways.

use std::collections::BTreeMap;
use std::sync::OnceLock;

/// One library gacast is built from, as its crate declares it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Library {
    pub name: String,
    pub version: String,
    pub license: String,
}

impl Library {
    /// How the card names the library: its name and its version.
    #[must_use]
    pub fn member_name(&self) -> String {
        format!("{} {}", self.name, self.version)
    }
}

/// The license gacast and its own crates are released under: `license` of the workspace
/// manifest.
pub const APP_LICENSE: &str = "MIT OR Apache-2.0";

/// The license of Rust itself: the compiler and the standard library are dual-licensed.
pub const RUST_LICENSE: &str = "MIT OR Apache-2.0";

/// The license of the denoise model's weights and network. `gacast-denoise` ships the
/// upstream license and the model's source beside the weights.
pub const MODEL_LICENSE: &str = "MIT";

/// Parses the inventory file. The test that keeps the file true shares this.
#[doc(hidden)]
#[must_use]
pub fn parse(source: &str) -> Vec<Library> {
    let table: toml::Table = source.parse().expect("the inventory is valid TOML");
    let entries = table
        .get("libraries")
        .and_then(toml::Value::as_array)
        .expect("the inventory holds a libraries array");
    entries
        .iter()
        .map(|entry| {
            let field = |key: &str| {
                entry
                    .get(key)
                    .and_then(toml::Value::as_str)
                    .unwrap_or_else(|| panic!("a library entry has no {key}"))
                    .to_owned()
            };
            Library {
                name: field("name"),
                version: field("version"),
                license: field("license"),
            }
        })
        .collect()
}

/// Every library, sorted by name and then version.
#[must_use]
pub fn libraries() -> &'static [Library] {
    static LIBRARIES: OnceLock<Vec<Library>> = OnceLock::new();
    LIBRARIES.get_or_init(|| parse(include_str!("../licenses/libraries.toml")))
}

/// A license and the libraries it covers, in the order the card shows them: the biggest
/// group first, ties by the license expression.
pub struct Group {
    /// The license expression as the card shows it (see [`normalize`]).
    pub license: String,
    /// The libraries of this group, sorted like [`libraries`].
    pub members: Vec<&'static Library>,
}

/// The libraries grouped by their license.
#[must_use]
pub fn groups() -> &'static [Group] {
    static GROUPS: OnceLock<Vec<Group>> = OnceLock::new();
    GROUPS.get_or_init(|| {
        let mut by_license: BTreeMap<String, Vec<&Library>> = BTreeMap::new();
        for library in libraries() {
            by_license
                .entry(normalize(&library.license))
                .or_default()
                .push(library);
        }
        let mut groups: Vec<Group> = by_license
            .into_iter()
            .map(|(license, members)| Group { license, members })
            .collect();
        groups.sort_by(|a, b| {
            b.members
                .len()
                .cmp(&a.members.len())
                .then_with(|| a.license.cmp(&b.license))
        });
        groups
    })
}

/// The license expression as the card shows it. SPDX alternatives do not depend on their
/// order, so `MIT/Apache-2.0`, `Apache-2.0 OR MIT` and `MIT OR Apache-2.0` are one group,
/// shown under one expression. An expression that mixes licenses (`AND`) or parenthesizes
/// them keeps the shape its crate declares.
#[must_use]
pub fn normalize(license: &str) -> String {
    let flat = license
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace('/', " OR ");
    let flat = flat.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.contains('(') || flat.contains(" AND ") {
        return flat;
    }
    let mut choices: Vec<&str> = flat.split(" OR ").map(str::trim).collect();
    choices.sort_unstable();
    choices.dedup();
    choices.join(" OR ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_group_holds_the_variants_of_one_license() {
        assert_eq!(normalize("MIT OR Apache-2.0"), normalize("MIT/Apache-2.0"));
        assert_eq!(
            normalize("MIT / Apache-2.0"),
            normalize("Apache-2.0 OR MIT")
        );
    }

    #[test]
    fn a_mixed_license_keeps_its_shape() {
        assert_eq!(normalize("Apache-2.0 AND MIT"), "Apache-2.0 AND MIT");
        assert_eq!(
            normalize("(MIT OR Apache-2.0) AND Unicode-3.0"),
            "(MIT OR Apache-2.0) AND Unicode-3.0"
        );
    }
}
