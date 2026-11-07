//! Pictures for the 64 verification emoji.
//!
//! Each one is the emoji itself, as the other client shows it, with its name under it in the
//! language of the window. Both sides compare picture and name.

use schnellui::widgets::{Align, AnyView, Column, Justify, Text};

use super::common::boxed;
use crate::theme::size;

/// The name of the emoji the spec calls `english`, in the language of the window. A name the
/// table lacks stays as it came.
pub(super) fn name(ui: &crate::ui::Ui, english: &str) -> String {
    if crate::sas::listed(english) {
        ui.t(&format!(
            "emoji.{}",
            english.to_lowercase().replace(' ', "_")
        ))
    } else {
        english.to_owned()
    }
}

/// The picture for the emoji called `name`: the symbol the other side sent, or the spec's
/// emoji for that name when it sent none.
pub(super) fn picture(symbol: &str, name: &str) -> AnyView {
    let shown = if symbol.trim().is_empty() {
        crate::sas::symbol(name).unwrap_or_default()
    } else {
        symbol
    };
    // The box keeps every cell as tall as the next, whatever the font makes of one emoji.
    boxed(
        Column::new()
            .height(size::SAS_EMOJI)
            .align(Align::Center)
            .justify(Justify::Center)
            .child(Text::new(shown.to_owned()).size(size::SAS_FACE)),
    )
}
