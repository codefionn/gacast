//! The Add dialog: create a space, or join by address or link.

use gacast_core::Command;
use schnellui::widgets::{
    Align, AnyView, Attribute, ButtonAppearance, Column, Dialog, Divider, Row, Theme, View as _,
};

use super::common::{body_wrapped, boxed, label_line, titled};
use crate::theme::{dialog_body, size, space, text};
use crate::ui::Ui;

/// Names the e2e tests click and type into.
pub mod names {
    pub const TITLE: &str = "Add a space";
    pub const CREATE_SPACE: &str = "Create space";
    pub const ADDRESS: &str = "Address or link";
    pub const JOIN: &str = "Join";
    pub const CANCEL: &str = "Cancel";
}

pub(super) fn add_dialog(ui: &Ui, t: &Theme) -> AnyView {
    let sig = ui.inner.sig;
    let (join, last_error) = (sig.join_pending, sig.last_error);
    let join_a = sig.join_pending;
    let forms = ui.inner.forms.borrow();
    let addr_ui = ui.clone();
    let (create_ui, join_ui, close_ui, dismiss_ui) =
        (ui.clone(), ui.clone(), ui.clone(), ui.clone());
    let joining = ui.t("add.joining");
    // Join has nothing to send until the field has text.
    let typed = sig.add_typed;
    typed.set(!forms.address.trim().is_empty());
    let body = Column::new()
        .gap(space::m())
        .width(dialog_body())
        .child(label_line(ui.t("add.join_title")))
        .child(
            // Join stands beside the field it sends, as Create space stands in its part. Join
            // is the dialog's filled button: Create space only opens another form.
            Row::new()
                .width(dialog_body())
                .gap(space::s())
                .align(Align::Center)
                .child(crate::ui::AnyViewRef::new(
                    ui.kept_ref(crate::ui::DIALOG_FOCUS_ADD_ADDRESS),
                    // The heading over it names the field, so it has no caption of its
                    // own. The hint shows what an address looks like.
                    crate::views::common::with_label(
                        schnellui::widgets::TextInput::new(forms.address.as_str())
                            .width(dialog_body() - crate::theme::button_min() - space::s())
                            .text_size(text::body())
                            .height(size::field())
                            .hint(ui.t("add.address_hint"))
                            .on_input(move |v| {
                                addr_ui.inner.forms.borrow_mut().address = v.to_owned();
                                let has = !v.trim().is_empty();
                                if typed.get() != has {
                                    typed.set(has);
                                }
                            }),
                        ui.t("add.address"),
                    ),
                ))
                .child(
                    crate::views::common::button(ui.t("home.join"))
                        .width(crate::theme::button_min())
                        .on_click(move || {
                            let address = join_ui.inner.forms.borrow().address.trim().to_owned();
                            if address.is_empty() {
                                return;
                            }
                            join_ui.inner.add_submitted.set(true);
                            join_ui.dispatch(Command::Join { address });
                        })
                        .reactive_attr(Attribute::Disabled, move || join_a.get() || !typed.get()),
                ),
        )
        .child(super::create::outcome(t, move || {
            if join.get() {
                (joining.clone(), false)
            } else {
                (last_error.get(), true)
            }
        }))
        .child(Divider::new())
        .child(label_line(ui.t("add.create_title")))
        .child(body_wrapped(ui.t("add.create_about")))
        // Create space belongs to its part, as Join belongs to its field: it opens the form
        // that takes the space's name and options. The footer has only the way out.
        .child(
            Row::new().child(
                crate::views::common::button(ui.t("add.create_space"))
                    .appearance(ButtonAppearance::Outline)
                    .on_click(move || {
                        create_ui.close_add();
                        create_ui.open_new_space();
                    }),
            ),
        )
        // A rule over the footer, as New room has, so Cancel does not read as part of the
        // space's section.
        .child(Divider::new())
        .child(crate::views::common::dialog_footer(
            dialog_body(),
            None,
            vec![boxed(
                crate::views::common::cancel_button(ui.t("dialog.cancel"))
                    .on_click(move || close_ui.close_add()),
            )],
        ));
    drop(forms);
    boxed(
        Dialog::new(ui.t("add.title"))
            .undecorated()
            .backdrop(crate::theme::scrim(t))
            .modal()
            .non_fixed()
            .width(size::dialog())
            .padding(space::l())
            .child(titled(ui.t("add.title"), body))
            .on_dismiss(move || dismiss_ui.close_add()),
    )
}
