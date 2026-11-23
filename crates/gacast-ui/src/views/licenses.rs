//! The Licenses card of Settings, General: what gacast is built from, and the license of
//! each part. gacast itself, Rust and the denoise model come first, then every library,
//! grouped by the license that covers it.

use schnellui::layout::EdgeInsets;
use schnellui::widgets::{
    Align, AnyView, Attribute, ButtonAppearance, Column, Flex, Pad, Row, Stack, Text, TextInput,
    Theme, View as _,
};
use schnellui_icons_md::{MdIcon, outlined};

use super::common::{boxed, muted, muted_wrapped, settings_card, with_label, with_value};
use crate::licenses;
use crate::theme::{GROW, SHRINK, size, space, text};
use crate::ui::{AnyViewRef, Ui};

/// Names the tests read.
pub mod names {
    /// The page title of the Licenses tab.
    pub const TITLE: &str = "Licenses";
    /// The title of the card the tab shows.
    pub const CARD: &str = "Everything gacast is built from";
    /// The row of gacast and its own crates.
    pub const APP: &str = "gacast";
    /// The row of the toolchain gacast is built with.
    pub const RUST: &str = "Rust";
    /// The row of the denoise model that ships with gacast.
    pub const MODEL: &str = "Noise model (GTCRN)";
    /// The heading over the library list.
    pub const LIBRARIES: &str = "Libraries";
    /// The filter field over the library list.
    pub const FILTER: &str = "Filter libraries";
    /// What the list says when the filter matches nothing.
    pub const NO_MATCH: &str = "No matching libraries or licenses.";
    /// The value of a group's row: whether its libraries show.
    pub const OPEN: &str = "open";
    pub const CLOSED: &str = "closed";
}

/// The parts that are no library of their own: gacast, the toolchain and the denoise model,
/// each with its license and, for the model, where it comes from. The names share one
/// column as wide as the longest, so the licenses start on one line down the card.
fn parts(ui: &Ui, t: &Theme) -> AnyView {
    let color = t.text_muted;
    let rows = [
        (ui.t("licenses.app"), licenses::APP_LICENSE),
        (ui.t("licenses.rust"), licenses::RUST_LICENSE),
        (ui.t("licenses.model"), licenses::MODEL_LICENSE),
    ];
    // The pitch of the Account page's facts. The values stretch over the rest of the card,
    // so the model's credit wraps there.
    let mut names = Column::new().gap(space::s()).align(Align::Start);
    let mut values = Column::new().gap(space::s()).align(Align::Stretch);
    let last = rows.len() - 1;
    for (index, (name, license)) in rows.into_iter().enumerate() {
        // A muted name and a bold value, as the facts of the Account page have them.
        names = names.child(
            Text::new(name)
                .size(text::body())
                .reactive_attr(Attribute::Color, move || color),
        );
        let value = Text::new(licenses::normalize(license))
            .size(text::body())
            .bold();
        // The model's credit hangs right under its license, in the value column, so it
        // reads as that row's footnote and not as a fourth row.
        values = if index == last {
            values.child(
                Column::new()
                    .gap(space::none())
                    .align(Align::Stretch)
                    .child(value)
                    .child(muted_wrapped(t, ui.t("licenses.model_source"))),
            )
        } else {
            values.child(value)
        };
    }
    boxed(
        Row::new()
            .gap(space::m())
            .align(Align::Start)
            .child(names)
            .child(
                Flex::new()
                    .grow(GROW)
                    .shrink(SHRINK)
                    .basis(space::none())
                    .child(values),
            ),
    )
}

/// The kept reference of a group's row, so the row keeps the keyboard when it opens or
/// closes.
fn group_focus(index: usize) -> String {
    format!("licenses/group/{index}")
}

/// One group of the library list: a row with the license and how many libraries it covers,
/// and under it the libraries while the group is open. The row opens and closes the group.
/// `members` are the ones to list and `open` says whether they show.
fn group_view(
    ui: &Ui,
    t: &Theme,
    index: usize,
    group: &licenses::Group,
    members: &[&licenses::Library],
    open: bool,
) -> AnyView {
    let all = group.members.len() as u64;
    // With a filter the count says how many of the group match.
    let count = if members.len() as u64 == all {
        ui.n("licenses.count", all, &[])
    } else {
        ui.f(
            "licenses.count_of",
            &[("shown", &(members.len() as u64)), ("count", &all)],
        )
    };
    let (toggle_ui, focus) = (ui.clone(), group_focus(index));
    let kept = ui.kept_ref(&focus);
    // The arrow says whether the group is open. The row is one button named by the license:
    // the arrow, the license and the count lie under it, so a click anywhere on them lands.
    // The arrow and the count keep to the first line of a license that wraps, where the
    // arrow of every other row is: centred, they slid down between its lines.
    let face = Row::new()
        .gap(space::xs())
        .align(Align::Start)
        .child(
            if open {
                MdIcon::outlined("expand_more", outlined::ICON_EXPAND_MORE)
            } else {
                MdIcon::outlined("chevron_right", outlined::ICON_CHEVRON_RIGHT)
            }
            .size(size::glyph())
            .color(t.text),
        )
        .child(
            // A long expression wraps onto more lines: cut short with an ellipsis, the end of
            // it was nowhere on the closed row. The row grows with it (see the padding below).
            Flex::new()
                .grow(GROW)
                .shrink(SHRINK)
                .basis(space::none())
                .min_width(space::none())
                .child(
                    Pad::insets(EdgeInsets {
                        top: crate::theme::glyph_line_drop(),
                        ..EdgeInsets::default()
                    })
                    .child(
                        Text::new(group.license.clone())
                            .size(text::body())
                            .wrap(schnellui::widgets::WrapMode::Word),
                    ),
                ),
        )
        // The count keeps a gap of its own from a license cut short, so the two never touch.
        .child(
            schnellui::widgets::Pad::insets(schnellui::layout::EdgeInsets {
                left: space::s(),
                top: crate::theme::glyph_line_drop(),
                ..Default::default()
            })
            .child(muted(t, count)),
        );
    let row = Stack::new()
        .fill()
        .min_height(size::field())
        .child(
            Row::new()
                .min_height(size::field())
                .align(Align::Center)
                .child(Column::new().width(space::xs()))
                .child(
                    Flex::new()
                        .grow(GROW)
                        .shrink(SHRINK)
                        .min_width(space::none())
                        .child(
                            // A one-line row is the field's height with this; a license
                            // that wraps gets the same air over and under its lines.
                            Pad::insets(EdgeInsets {
                                top: space::s(),
                                bottom: space::s(),
                                ..EdgeInsets::default()
                            })
                            .child(face),
                        ),
                ),
        )
        .child(AnyViewRef::new(
            kept,
            with_value(
                crate::views::common::button(group.license.clone())
                    .display(String::new())
                    .appearance(ButtonAppearance::Ghost)
                    .on_click(move || toggle_ui.toggle_license_group(index, &focus)),
                ui.t(if open {
                    "licenses.group_open"
                } else {
                    "licenses.group_closed"
                }),
            ),
        ));
    let mut column = Column::new().align(Align::Stretch).child(row);
    if open {
        let mut list = Column::new().gap(space::xs()).align(Align::Stretch);
        // In the text color: the libraries are what the group lists, and muted under their
        // license they read as a note about it.
        for library in members {
            list = list.child(
                schnellui::widgets::Text::new(library.member_name())
                    .size(crate::theme::text::body()),
            );
        }
        column = column.child(
            // A step in from the license's own words, so the libraries read as its children
            // and not as rows of the list beside it.
            Pad::insets(EdgeInsets {
                left: size::glyph() + space::s() + space::l(),
                bottom: space::s(),
                ..EdgeInsets::default()
            })
            .child(list),
        );
    }
    boxed(column)
}

/// The groups of the library list: every license with its count, closed until its row is
/// clicked. A filter shows only the groups it matches, open, with the libraries it matches:
/// all of a group whose license matches, else the ones whose name does.
pub(super) fn library_list(ui: &Ui, t: &Theme, key: &crate::ui::LicensesKey) -> AnyView {
    let filter = key.filter.as_str();
    let mut column = Column::new().align(Align::Stretch);
    let mut any = false;
    for (index, group) in licenses::groups().iter().enumerate() {
        let by_license = group.license.to_lowercase().contains(filter);
        let members: Vec<&licenses::Library> = group
            .members
            .iter()
            .copied()
            .filter(|library| by_license || library.member_name().to_lowercase().contains(filter))
            .collect();
        if members.is_empty() {
            continue;
        }
        any = true;
        let open = !filter.is_empty() || key.open.contains(&index);
        column = column.child(group_view(ui, t, index, group, &members, open));
    }
    if !any {
        column = column.child(muted_wrapped(t, ui.t("licenses.no_match")));
    }
    boxed(column)
}

/// The library list under its heading and its filter field. The list is a region of its own,
/// so typing in the field replaces the list and never the field.
fn libraries(ui: &Ui, t: &Theme) -> AnyView {
    let total = ui.f(
        "licenses.total",
        &[("count", &(licenses::libraries().len() as u64))],
    );
    let key = ui.licenses_key();
    let reference = ui.inner.regions.profile_licenses.begin(key.clone());
    let input_ui = ui.clone();
    boxed(
        Column::new()
            .gap(space::s())
            .align(Align::Stretch)
            .child(
                Row::new()
                    .gap(space::s())
                    .align(Align::Center)
                    .child(
                        Text::new(ui.t("licenses.libraries"))
                            .size(text::body())
                            .bold(),
                    )
                    .child(muted(t, total)),
            )
            .child(
                // A search icon inside the field's end, as the emoji picker's search has it,
                // so the field reads as a search before anything is typed. It lies over the
                // field and is nothing to click on.
                Row::new().child(
                    Stack::new()
                        .size(crate::theme::settings_field(), size::field())
                        .child(with_label(
                            TextInput::new(key.filter.clone())
                                .hint(ui.t("licenses.filter_hint"))
                                .text_size(text::body())
                                .height(size::field())
                                .width(crate::theme::settings_field())
                                .on_input(move |typed| input_ui.set_licenses_filter(typed)),
                            ui.t("licenses.filter"),
                        ))
                        .child(
                            Row::new()
                                .fill()
                                .align(Align::Center)
                                .justify(schnellui::widgets::Justify::End)
                                .child(
                                    MdIcon::outlined("search", outlined::ICON_SEARCH)
                                        .size(size::glyph_small())
                                        .color(t.text_muted),
                                )
                                .child(Column::new().width(space::m())),
                        ),
                ),
            )
            .child(AnyViewRef::new(
                reference,
                super::profile_licenses(ui, &key),
            )),
    )
}

/// The Licenses card of the Licenses tab.
pub(super) fn card(ui: &Ui, t: &Theme) -> AnyView {
    settings_card(
        t,
        ui.t("licenses.card"),
        ui.t("licenses.about"),
        boxed(
            Column::new()
                .gap(space::l())
                .align(Align::Stretch)
                .child(parts(ui, t))
                .child(libraries(ui, t)),
        ),
    )
}
