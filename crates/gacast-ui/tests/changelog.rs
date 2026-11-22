//! The changelog behind Settings > Changelog: `CHANGELOG.md` at the repository root conforms to
//! Keep a Changelog, parses cleanly with `[Unreleased]` attributed to the app's own version,
//! and renders in Settings without ever exposing "Unreleased".

mod common;

use common::{mentions, open_tab, serial, settle, start};
use gacast_ui::changelog::{self, Kind};
use gacast_ui::{Language, SettingsTab, fixtures, names};

#[test]
fn changelog_md_follows_keep_a_changelog_and_replaces_unreleased_with_app_version() {
    let source = changelog::SOURCE;
    assert!(
        source.starts_with("# Changelog\n") || source.starts_with("# Changelog\r\n"),
        "CHANGELOG.md must start with `# Changelog`"
    );
    assert!(
        source.contains("## [Unreleased]"),
        "CHANGELOG.md must have an `## [Unreleased]` heading"
    );

    let releases = changelog::releases();
    assert!(
        !releases.is_empty(),
        "CHANGELOG.md must contain at least one release or unreleased entry"
    );
    for release in releases {
        assert!(
            !release.version.eq_ignore_ascii_case("unreleased"),
            "Unreleased must be replaced by the app version"
        );
        assert!(
            !release.sections.is_empty(),
            "release {} has no sections",
            release.version
        );
        for section in &release.sections {
            assert!(
                !matches!(section.kind, Kind::Other(_)),
                "release {} has a non-standard Keep a Changelog section: {:?}",
                release.version,
                section.kind
            );
            assert!(
                !section.items.is_empty(),
                "release {} section {:?} has no items",
                release.version,
                section.kind
            );
        }
    }
    assert!(
        releases.iter().any(|r| r.version == changelog::APP_VERSION),
        "current app version {} must appear in the resolved changelog",
        changelog::APP_VERSION
    );
}

#[test]
fn settings_changelog_tab_shows_app_version_entries_and_hides_unreleased() {
    let _guard = serial();
    let (ui, mut sim, _sink) = start(fixtures::signed_in_with_spaces());
    open_tab(&ui, &mut sim, SettingsTab::Changelog);

    let expected_version = format!("gacast {}", changelog::APP_VERSION);
    assert!(mentions(&sim, names::changelog::CARD));
    assert!(mentions(&sim, &expected_version));
    assert!(!mentions(&sim, "Unreleased"));

    let first_release = &changelog::releases()[0];
    let first_item = &first_release.sections[0].items[0];
    assert!(mentions(&sim, first_item));

    // Switching to German localizes the card and section headings while keeping the entries.
    ui.choose_language(Language::De);
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "Was sich in gacast geändert hat"));
    assert!(mentions(&sim, &expected_version));
    assert!(mentions(&sim, first_item));
}
