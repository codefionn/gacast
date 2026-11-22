//! The parsed changelog behind the Changelog tab of Settings.
//!
//! `CHANGELOG.md` at the repository root follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).
//! It is embedded at compile time and parsed once. Any `[Unreleased]` section is attributed to
//! the version this build is released under ([`APP_VERSION`]), so users reading Settings in a
//! released build see the version they are running instead of "Unreleased".

use std::sync::OnceLock;

/// The workspace's version, which is the version the app is released under.
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// The embedded `CHANGELOG.md` source from the repository root.
pub const SOURCE: &str = include_str!("../../../CHANGELOG.md");

/// One release in the changelog, newest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    /// The release version (for example `"0.1.0"`).
    pub version: String,
    /// Optional ISO release date (for example `"2026-11-22"`).
    pub date: Option<String>,
    /// Whether the release heading carried a `[YANKED]` marker.
    pub yanked: bool,
    /// Non-empty sections under this release, in order.
    pub sections: Vec<Section>,
}

/// One Keep a Changelog category inside a [`Release`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    pub kind: Kind,
    pub items: Vec<String>,
}

/// The standard Keep a Changelog section kinds, plus a fallback for any other heading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    Added,
    Changed,
    Deprecated,
    Removed,
    Fixed,
    Security,
    Other(String),
}

impl Kind {
    /// Parses a `### <heading>` title into a [`Kind`].
    #[must_use]
    pub fn parse(heading: &str) -> Self {
        let trimmed = heading.trim();
        if trimmed.eq_ignore_ascii_case("added") {
            Self::Added
        } else if trimmed.eq_ignore_ascii_case("changed") {
            Self::Changed
        } else if trimmed.eq_ignore_ascii_case("deprecated") {
            Self::Deprecated
        } else if trimmed.eq_ignore_ascii_case("removed") {
            Self::Removed
        } else if trimmed.eq_ignore_ascii_case("fixed") {
            Self::Fixed
        } else if trimmed.eq_ignore_ascii_case("security") {
            Self::Security
        } else {
            Self::Other(trimmed.to_owned())
        }
    }

    /// The message catalog key for a standard section heading, if this is one.
    #[must_use]
    pub fn catalog_key(&self) -> Option<&'static str> {
        match self {
            Self::Added => Some("changelog.section.added"),
            Self::Changed => Some("changelog.section.changed"),
            Self::Deprecated => Some("changelog.section.deprecated"),
            Self::Removed => Some("changelog.section.removed"),
            Self::Fixed => Some("changelog.section.fixed"),
            Self::Security => Some("changelog.section.security"),
            Self::Other(_) => None,
        }
    }

    /// Canonical Keep a Changelog sort rank for merging sections.
    fn rank(&self) -> u8 {
        match self {
            Self::Added => 0,
            Self::Changed => 1,
            Self::Deprecated => 2,
            Self::Removed => 3,
            Self::Fixed => 4,
            Self::Security => 5,
            Self::Other(_) => 6,
        }
    }
}

/// Every release in `CHANGELOG.md`, newest first, with `[Unreleased]` replaced by
/// [`APP_VERSION`].
#[must_use]
pub fn releases() -> &'static [Release] {
    static RELEASES: OnceLock<Vec<Release>> = OnceLock::new();
    RELEASES.get_or_init(|| parse(SOURCE, APP_VERSION))
}

/// Parses Keep a Changelog Markdown (`source`) for a build released under `app_version`.
///
/// Any `[Unreleased]` section is attributed to `app_version`:
/// - An empty `[Unreleased]` section is omitted.
/// - If `app_version` does not yet have its own section, `[Unreleased]` becomes `app_version`.
/// - If `app_version` already has a section, `[Unreleased]`'s entries are merged into it so
///   `"Unreleased"` never appears in Settings and `app_version` is never listed twice.
#[must_use]
pub fn parse(source: &str, app_version: &str) -> Vec<Release> {
    let mut raw: Vec<(bool, Release)> = Vec::new();
    let mut current: Option<(bool, Release)> = None;
    let mut section: Option<Section> = None;

    let flush_section = |section: &mut Option<Section>, current: &mut Option<(bool, Release)>| {
        if let Some(sec) = section.take()
            && !sec.items.is_empty()
            && let Some((_, release)) = current.as_mut()
        {
            release.sections.push(sec);
        }
    };

    let flush_release = |section: &mut Option<Section>,
                         current: &mut Option<(bool, Release)>,
                         raw: &mut Vec<(bool, Release)>| {
        flush_section(section, current);
        if let Some(entry) = current.take() {
            raw.push(entry);
        }
    };

    for raw_line in source.lines() {
        let trimmed = raw_line.trim();
        // Reference-style Markdown links at the bottom of the file: `[Unreleased]: https://...`
        if trimmed.starts_with('[') && trimmed.contains("]:") {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("## ") {
            flush_release(&mut section, &mut current, &mut raw);
            if let Some((is_unreleased, release)) = parse_release_heading(rest) {
                current = Some((is_unreleased, release));
            }
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("### ") {
            flush_section(&mut section, &mut current);
            if current.is_some() {
                section = Some(Section {
                    kind: Kind::parse(rest),
                    items: Vec::new(),
                });
            }
            continue;
        }
        if let Some(item) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            let text = clean_inline_markdown(item.trim());
            if !text.is_empty()
                && let Some(sec) = section.as_mut()
            {
                sec.items.push(text);
            }
            continue;
        }
        // Continuation line of a wrapped bullet item.
        if !trimmed.is_empty()
            && (raw_line.starts_with(' ') || raw_line.starts_with('\t'))
            && let Some(sec) = section.as_mut()
            && let Some(last) = sec.items.last_mut()
        {
            let cont = clean_inline_markdown(trimmed);
            if !cont.is_empty() {
                last.push(' ');
                last.push_str(&cont);
            }
        }
    }
    flush_release(&mut section, &mut current, &mut raw);

    resolve_unreleased(raw, app_version)
}

/// Parses the text after `## ` in a Keep a Changelog release heading.
///
/// Accepts `[Unreleased]`, `Unreleased`, `[0.1.0] - 2026-11-22`, `[0.1.0] - 2026-11-22 [YANKED]`,
/// `[0.1.0]`, and unbracketed variants.
fn parse_release_heading(heading: &str) -> Option<(bool, Release)> {
    let mut rest = heading.trim();
    if rest.is_empty() {
        return None;
    }
    let yanked = rest.to_ascii_uppercase().ends_with("[YANKED]");
    if yanked {
        rest = rest[..rest.len() - "[YANKED]".len()].trim_end();
    }

    let (version_part, date_part) = if let Some(after_open) = rest.strip_prefix('[') {
        let close = after_open.find(']')?;
        let ver = after_open[..close].trim();
        let tail = after_open[close + 1..].trim();
        (ver, tail)
    } else if let Some((ver, tail)) = rest.split_once(" - ") {
        (ver.trim(), tail.trim())
    } else {
        (rest, "")
    };

    if version_part.is_empty() {
        return None;
    }

    let date_clean = date_part
        .strip_prefix('-')
        .or_else(|| date_part.strip_prefix('\u{2013}'))
        .map_or(date_part, str::trim)
        .trim();
    let date = (!date_clean.is_empty()).then(|| date_clean.to_owned());

    let is_unreleased = version_part.eq_ignore_ascii_case("unreleased");
    Some((
        is_unreleased,
        Release {
            version: version_part.to_owned(),
            date,
            yanked,
            sections: Vec::new(),
        },
    ))
}

/// Replaces any `[Unreleased]` release with `app_version`, dropping empty unreleased sections
/// and merging into an existing `app_version` release if one is already present.
fn resolve_unreleased(raw: Vec<(bool, Release)>, app_version: &str) -> Vec<Release> {
    let mut unreleased: Vec<Release> = Vec::new();
    let mut releases: Vec<Release> = Vec::new();

    for (is_unreleased, release) in raw {
        if is_unreleased {
            if !release.sections.is_empty() {
                unreleased.push(release);
            }
        } else if !release.sections.is_empty() {
            releases.push(release);
        }
    }

    for mut pending in unreleased.into_iter().rev() {
        if let Some(existing) = releases.iter_mut().find(|r| r.version == app_version) {
            merge_sections(&mut existing.sections, pending.sections);
        } else {
            pending.version = app_version.to_owned();
            releases.insert(0, pending);
        }
    }

    releases
}

/// Merges `incoming` sections into `target`, preserving standard Keep a Changelog section order.
fn merge_sections(target: &mut Vec<Section>, incoming: Vec<Section>) {
    for section in incoming {
        if let Some(existing) = target.iter_mut().find(|s| s.kind == section.kind) {
            existing.items.extend(section.items);
        } else {
            target.push(section);
        }
    }
    target.sort_by_key(|s| s.kind.rank());
}

/// Turns simple inline Markdown (`[label](url)`, `` `code` ``, `**bold**`) into plain text for
/// rendering in Settings without raw punctuation noise.
fn clean_inline_markdown(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < chars.len() {
        // Inline link: `[label](url)` -> `label`.
        if chars[i] == '['
            && let Some(close_bracket) = chars[i + 1..].iter().position(|&c| c == ']')
        {
            let bracket_end = i + 1 + close_bracket;
            if chars.get(bracket_end + 1) == Some(&'(')
                && let Some(close_paren) = chars[bracket_end + 2..].iter().position(|&c| c == ')')
            {
                let label: String = chars[i + 1..bracket_end].iter().collect();
                out.push_str(&clean_inline_markdown(&label));
                i = bracket_end + 2 + close_paren + 1;
                continue;
            }
        }
        // Inline code: `` `code` `` -> `code`.
        if chars[i] == '`'
            && let Some(close) = chars[i + 1..].iter().position(|&c| c == '`')
        {
            for &ch in &chars[i + 1..i + 1 + close] {
                out.push(ch);
            }
            i = i + 1 + close + 1;
            continue;
        }
        // Bold: `**text**` -> `text`.
        if chars[i] == '*'
            && chars.get(i + 1) == Some(&'*')
            && let Some(close) = (i + 2..chars.len().saturating_sub(1))
                .find(|&j| chars[j] == '*' && chars[j + 1] == '*')
        {
            let inner: String = chars[i + 2..close].iter().collect();
            out.push_str(&clean_inline_markdown(&inner));
            i = close + 2;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unreleased_is_replaced_by_the_app_version() {
        let md = "\
# Changelog

## [Unreleased]

### Added
- New feature A.

### Fixed
- Bug fix B.

[Unreleased]: https://example.com/compare/v0.1.0...HEAD
";
        let releases = parse(md, "0.2.0");
        assert_eq!(releases.len(), 1);
        assert_eq!(releases[0].version, "0.2.0");
        assert_eq!(releases[0].date, None);
        assert_eq!(
            releases[0].sections,
            vec![
                Section {
                    kind: Kind::Added,
                    items: vec!["New feature A.".to_owned()],
                },
                Section {
                    kind: Kind::Fixed,
                    items: vec!["Bug fix B.".to_owned()],
                },
            ]
        );
    }

    #[test]
    fn empty_unreleased_section_is_omitted() {
        let md = "\
# Changelog

## [Unreleased]

## [0.1.0] - 2026-11-22

### Added
- First release.
";
        let releases = parse(md, "0.1.0");
        assert_eq!(releases.len(), 1);
        assert_eq!(releases[0].version, "0.1.0");
        assert_eq!(releases[0].date.as_deref(), Some("2026-11-22"));
    }

    #[test]
    fn unreleased_merges_into_matching_app_version_without_duplicates() {
        let md = "\
# Changelog

## [Unreleased]

### Fixed
- Late fix for 0.1.0.

## [0.1.0] - 2026-11-22

### Added
- Initial release.
";
        let releases = parse(md, "0.1.0");
        assert_eq!(releases.len(), 1);
        assert_eq!(releases[0].version, "0.1.0");
        assert_eq!(releases[0].date.as_deref(), Some("2026-11-22"));
        assert_eq!(releases[0].sections.len(), 2);
        assert_eq!(releases[0].sections[0].kind, Kind::Added);
        assert_eq!(releases[0].sections[1].kind, Kind::Fixed);
        assert_eq!(releases[0].sections[1].items, vec!["Late fix for 0.1.0."]);
    }

    #[test]
    fn multiple_releases_preserve_newest_first_order_and_yanked_flag() {
        let md = "\
# Changelog

## [Unreleased]

### Changed
- Improved speed.

## [0.2.0] - 2026-12-01 [YANKED]

### Fixed
- Hotfix.

## [0.1.0] - 2026-11-22

### Added
- Initial release.
";
        let releases = parse(md, "0.3.0");
        assert_eq!(releases.len(), 3);
        assert_eq!(releases[0].version, "0.3.0");
        assert_eq!(releases[1].version, "0.2.0");
        assert!(releases[1].yanked);
        assert_eq!(releases[1].date.as_deref(), Some("2026-12-01"));
        assert_eq!(releases[2].version, "0.1.0");
        assert!(!releases[2].yanked);
    }

    #[test]
    fn wrapped_bullets_and_inline_markdown_are_cleaned() {
        let md = "\
## [0.1.0] - 2026-11-22

### Fixed
- Allow calls through `HTTPS_PROXY` with **native** [TLS roots](https://example.com)
  across all platforms.
";
        let releases = parse(md, "0.1.0");
        assert_eq!(
            releases[0].sections[0].items,
            vec!["Allow calls through HTTPS_PROXY with native TLS roots across all platforms."]
        );
    }
}
