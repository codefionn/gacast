//! The Changelog card of Settings: notable additions, changes, fixes and security updates for
//! each release, parsed from `CHANGELOG.md` with `[Unreleased]` attributed to the version this
//! build was released under.

use schnellui::widgets::{Align, AnyView, Column, Flex, Row, Text, Theme, WrapMode};

use super::common::{boxed, muted, muted_wrapped, part_rule, settings_card};
use crate::changelog::{self, Kind, Release, Section};
use crate::theme::{GROW, SHRINK, space, text};
use crate::ui::Ui;

/// Names the tests read.
pub mod names {
    /// The page title of the Changelog tab.
    pub const TITLE: &str = "Changelog";
    /// The title of the card the tab shows.
    pub const CARD: &str = "What changed in gacast";
    /// The heading of an Added section.
    pub const ADDED: &str = "Added";
    /// The heading of a Changed section.
    pub const CHANGED: &str = "Changed";
    /// The heading of a Deprecated section.
    pub const DEPRECATED: &str = "Deprecated";
    /// The heading of a Removed section.
    pub const REMOVED: &str = "Removed";
    /// The heading of a Fixed section.
    pub const FIXED: &str = "Fixed";
    /// The heading of a Security section.
    pub const SECURITY: &str = "Security";
}

/// The localized title of `kind`.
fn section_title(ui: &Ui, kind: &Kind) -> String {
    match kind.catalog_key() {
        Some(key) => ui.t(key),
        None => match kind {
            Kind::Other(title) => title.clone(),
            _ => String::new(),
        },
    }
}

/// One bullet item of a changelog section: a bullet mark and a wrapping text column beside it,
/// so wrapped lines hang cleanly under the text instead of under the bullet.
fn bullet_row(t: &Theme, item: &str) -> AnyView {
    boxed(
        Row::new()
            .gap(space::s())
            .align(Align::Start)
            .child(muted(t, "\u{2022}"))
            .child(
                Flex::new()
                    .grow(GROW)
                    .shrink(SHRINK)
                    .basis(space::none())
                    .min_width(space::none())
                    // The items run to the card's edge, as every card's words do: the card
                    // already keeps a width that reads, and a shorter measure inside it left
                    // a ragged empty strip down its right side.
                    .child(
                        Text::new(item.to_owned())
                            .size(text::body())
                            .wrap(WrapMode::Word),
                    ),
            ),
    )
}

/// One category (`Added`, `Changed`, `Fixed`, ...) and its items.
fn section_view(ui: &Ui, t: &Theme, section: &Section) -> AnyView {
    // A gap between the items, so a bullet that wraps over two lines is not read as running on
    // into the next one.
    let mut list = Column::new().gap(space::s()).align(Align::Stretch);
    for item in &section.items {
        list = list.child(bullet_row(t, item));
    }
    boxed(
        // The section's name bold in the body size, a step under its release: Added and
        // Fixed head their lists, and the release heads them.
        Column::new()
            .gap(space::s())
            .align(Align::Stretch)
            .child(
                Text::new(section_title(ui, &section.kind))
                    .size(text::body())
                    .bold(),
            )
            .child(list),
    )
}

/// One release: its version heading, optional release date and yanked note, and its sections.
fn release_view(ui: &Ui, t: &Theme, release: &Release) -> AnyView {
    let version = ui.f("changelog.version", &[("version", &release.version)]);
    let mut header = Row::new()
        .gap(space::s())
        .align(Align::Center)
        // The release heads its sections in the card title's size: in the larger title size
        // it stood over the card's own title and turned the page upside down.
        .child(Text::new(version).size(text::lead()).bold());
    if let Some(date) = &release.date {
        header = header.child(muted(t, date.clone()));
    }
    if release.yanked {
        header = header.child(muted(t, ui.t("changelog.yanked")));
    }
    // More air between sections than inside one, so each list ends before the next name.
    let mut body = Column::new()
        .gap(space::l())
        .align(Align::Stretch)
        .child(header);
    for section in &release.sections {
        body = body.child(section_view(ui, t, section));
    }
    boxed(body)
}

/// The Changelog card of the Changelog tab.
pub(super) fn card(ui: &Ui, t: &Theme) -> AnyView {
    let releases = changelog::releases();
    let mut body = Column::new().gap(space::m()).align(Align::Stretch);
    if releases.is_empty() {
        body = body.child(muted_wrapped(t, ui.t("changelog.empty")));
    } else {
        for (index, release) in releases.iter().enumerate() {
            if index > 0 {
                body = body.child(part_rule());
            }
            body = body.child(release_view(ui, t, release));
        }
    }
    settings_card(t, ui.t("changelog.card"), ui.t("changelog.about"), body)
}
