//! The Send picture dialog: a picture pasted into a composer, shown small, with the room it
//! goes to. Send takes the keyboard, so Enter sends it; Escape and Cancel drop it.

use schnellui::widgets::{
    Align, AnyView, Attribute, Checkbox, Column, Image, Row, Text, Theme, View as _, WrapMode,
};

use super::common::boxed;
use crate::theme::{dialog_body, space, text};
use crate::ui::{AnyViewRef, PasteKey, Ui};

/// Names the tests look for.
pub mod names {
    pub const TITLE: &str = "Send picture";
    pub const SEND: &str = "Send";
    pub const SPOILER: &str = "Mark as spoiler";
}

pub(super) fn dialog(ui: &Ui, t: &Theme, key: &PasteKey) -> AnyView {
    let (send_ui, cancel_ui, dismiss_ui, spoiler_ui) =
        (ui.clone(), ui.clone(), ui.clone(), ui.clone());
    let (max_w, max_h) = crate::theme::paste_preview();
    let mut body = Column::new()
        .align(Align::Center)
        .gap(space::m())
        .width(dialog_body());
    if let Some((w, h, rgba)) = ui.paste_preview(max_w, max_h) {
        body = body.child(
            Image::from_shared_rgba(w, h, rgba)
                .size(w as f32, h as f32)
                .alt(ui.t("paste.preview")),
        );
    }
    let muted = t.text_muted;
    let words = ui.f(
        "paste.about",
        &[
            ("width", &key.width),
            ("height", &key.height),
            ("room", &key.room),
        ],
    );
    let body = body
        .child(
            Text::new(words)
                .size(text::body())
                .wrap(WrapMode::Word)
                .min_width(dialog_body())
                .reactive_attr(Attribute::Color, move || muted),
        )
        // Off unless the composer's toggle was on: the picture is hidden until clicked in
        // clients that know MSC4193 spoilers.
        .child({
            let label = ui.t("paste.spoiler");
            Row::new()
                .gap(space::s())
                .align(Align::Center)
                .child(
                    Checkbox::new(ui.paste_spoiler())
                        .name(label.clone())
                        .on_toggle(move |on| spoiler_ui.set_paste_spoiler(on)),
                )
                .child(Text::new(label).size(text::body()))
        })
        .child(super::common::dialog_footer(
            dialog_body(),
            None,
            vec![
                boxed(
                    super::common::cancel_button(ui.t("dialog.cancel"))
                        .on_click(move || cancel_ui.cancel_paste()),
                ),
                boxed(AnyViewRef::new(
                    ui.kept_ref(crate::ui::PASTE_SEND),
                    super::common::button(ui.t("paste.send"))
                        .on_click(move || send_ui.send_pasted()),
                )),
            ],
        ));
    super::common::dialog_frame(ui, t, ui.t("paste.title"), body, move || {
        dismiss_ui.cancel_paste();
    })
}
