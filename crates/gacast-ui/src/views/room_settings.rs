//! The room settings dialog: name, topic, picture, who may join, who reads the history, the
//! addresses, encryption and the room directory. A control the user's power level does not
//! allow is disabled. Each change goes out on its own and its section shows that it is saving,
//! or why it failed: a choice the moment it is made, the name and the topic on Enter or when
//! their field loses the keyboard. The settings stand on pages under a row of tabs. The foot
//! has nothing to save: it says whether the changes went through, beside Done.

use gacast_core::{
    HistoryVisibility, JoinRule, RoomSettings, RoomSettingsPanel, SettingChange, SettingsField,
};
use schnellui::a11y::Role;
use schnellui::layout::EdgeInsets;
use schnellui::widgets::{
    Align, AnyView, Attribute, ButtonAppearance, Column, Dropdown, DropdownOption, Flex,
    FocusWithin, Pad, Radio, Row, Scroll, Stack, Switch, Tab, TabAppearance, TabBar, Text,
    TextInput, Theme, View as _, WrapMode,
};

use super::common::{
    boxed, button, cancel_button, dialog_footer, error_line, label_line, muted, muted_wrapped,
    with_label, with_role,
};
use crate::theme::{GROW, SHRINK, dialog_body, size, space, text};
use crate::ui::{AnyViewRef, DropdownRef, RoomSettingsKey, RoomSettingsPage, Ui};

/// Names the tests look for.
pub mod names {
    pub const OPEN: &str = "Room settings";
    pub const TITLE: &str = "Room settings";
    /// The name field. What is typed saves on Enter or when the field loses the keyboard.
    pub const NAME: &str = "Room name";
    /// The topic field, which saves the way the name does.
    pub const TOPIC: &str = "Topic";
    /// Under a refused name or topic: puts the room's value back into the field.
    pub const UNDO: &str = "Undo my change";
    pub const UPLOAD_AVATAR: &str = "Upload picture";
    pub const REMOVE_AVATAR: &str = "Remove picture";
    pub const JOIN_RULE: &str = "Who can join";
    pub const INVITE: &str = "Private";
    pub const SPACE_MEMBERS: &str = "Space members";
    pub const KNOCK: &str = "Ask to join";
    pub const PUBLIC: &str = "Public";
    pub const SPACE: &str = "Space whose members can join";
    pub const HISTORY: &str = "Who can read the history";
    pub const SHARED: &str = "Members (full history)";
    pub const INVITED: &str = "Members (since invited)";
    pub const JOINED: &str = "Members (since joined)";
    pub const WORLD: &str = "Anyone (including non-members)";
    pub const NEW_ALIAS: &str = "New address";
    pub const ADD_ALIAS: &str = "Add";
    pub const ENCRYPT: &str = "Turn on encryption";
    pub const ENCRYPTED: &str = "Encryption is on. It cannot be turned off.";
    pub const ENCRYPT_TITLE: &str = "Turn on encryption?";
    pub const ENCRYPT_CONFIRM: &str = "Turn on";
    pub const PUBLISH: &str = "Publish to the room directory";
    pub const SAVING: &str = "Saving";
    /// The foot once every change went through.
    pub const ALL_SAVED: &str = "All changes saved";
    /// The foot before any change.
    pub const SAVES_ITSELF: &str = "Changes save as you make them.";
    /// The foot after a change failed.
    pub const NOT_SAVED: &str = "This change was not saved.";
    pub const DISCARD_CLOSE: &str = "Discard and close";
    pub const NO_RIGHTS: &str = "Only moderators and admins can change this room's settings.";
    /// The note when the user may change some of the settings and not others.
    pub const SOME_RIGHTS: &str = "Your role lets you change only some of this room's settings.";
    /// The tabs over the pages.
    pub const GENERAL: &str = "General";
    pub const ACCESS: &str = "Access";
    pub const ADDRESSES: &str = "Addresses";
    pub const MESSAGES: &str = "Messages";
    pub const DONE: &str = "Done";
    /// The entry of a space's menu, and the title of the dialog it opens.
    pub const SPACE_OPEN: &str = "Space settings";
    pub const SPACE_NAME: &str = "Space name";

    /// The button that makes `alias` the main address.
    pub fn make_main(alias: &str) -> String {
        format!("Make {alias} the main address")
    }

    /// The button that removes `alias`.
    pub fn remove(alias: &str) -> String {
        format!("Remove {alias}")
    }
}

/// The words of the dialog, which differ where it is about a space.
fn words(ui: &Ui, panel: &RoomSettingsPanel, room: &'static str, space: &'static str) -> String {
    ui.t(if panel.space { space } else { room })
}

pub(super) fn dialog(ui: &Ui, t: &Theme, key: &RoomSettingsKey) -> AnyView {
    let dismiss_ui = ui.clone();
    let panel = &key.panel;
    let title = words(
        ui,
        panel,
        "room_settings.title",
        "room_settings.title_space",
    );
    // As tall as the tallest page, up to what the window allows: the dialog keeps its size
    // and its place when a tab is picked, and a short page leaves no empty foot taller than
    // the page. Before the settings come it is as tall as a room's that may all be changed.
    let window =
        crate::theme::room_form_height(crate::theme::dialog_window(ui.inner.window.get().1));
    let most = crate::theme::room_settings_area(false, true, Some(true), true).min(window);
    let area = match &panel.settings {
        None => Column::new()
            .width(dialog_body())
            .height(most)
            .align(Align::Center)
            .justify(schnellui::widgets::Justify::Center)
            .child(super::common::loading_line(
                t,
                ui.t("room_settings.loading"),
            )),
        Some(settings) => {
            let pages = RoomSettingsPage::of(panel.space);
            let page = if pages.contains(&key.page) {
                key.page
            } else {
                RoomSettingsPage::General
            };
            let note = rights_note(ui, t, panel, settings);
            let height = crate::theme::room_settings_area(
                note.is_some(),
                may(panel, SettingsField::JoinRule),
                (!panel.space).then(|| may(panel, SettingsField::History)),
                !panel.space
                    && panel.allowed(SettingsField::JoinRule)
                    && key.restricted
                    && !key.spaces.is_empty(),
            )
            .min(window);
            let mut area = Column::new()
                .width(dialog_body())
                .height(height)
                .gap(space::none())
                .align(Align::Stretch);
            // Over the tabs, so it is in sight on every page, before anything is typed.
            if let Some(note) = note {
                area = area.child(
                    Pad::insets(EdgeInsets {
                        bottom: space::m(),
                        ..EdgeInsets::default()
                    })
                    .child(note),
                );
            }
            let scroll = super::common::scroll_edges(
                t.surface,
                Scroll::new()
                    .label(ui.t(page.label_id()))
                    .scrollbar(true)
                    .fit_width()
                    .child(super::common::scroll_pad(page_form(
                        ui, t, key, settings, page,
                    ))),
            );
            area.child(entering_saves(ui, tabs(ui, t, pages, page)))
                .child(
                    Flex::new()
                        .grow(GROW)
                        .shrink(SHRINK)
                        .basis(space::none())
                        .min_height(space::none())
                        .child(scroll),
                )
        }
    };
    let body = Column::new()
        .align(Align::Stretch)
        .gap(space::m())
        .width(dialog_body())
        .child(super::common::scroll_under_title(area))
        .child(footer(ui, t, key));
    // A click beside the dialog or Escape closes it as Done does, so a name still being
    // typed is saved and not lost.
    super::common::dialog_frame(ui, t, title, body, move || dismiss_ui.close_room_settings())
}

/// The settings of `page`, one section under the other.
fn page_form(
    ui: &Ui,
    t: &Theme,
    key: &RoomSettingsKey,
    settings: &RoomSettings,
    page: RoomSettingsPage,
) -> Column {
    let panel = &key.panel;
    // No width of its own: the scroll area hands it the body's width, less the scrollbar's
    // strip only while the page overflows, so the fields reach the rules and tabs around them.
    let form = Column::new().gap(space::l()).align(Align::Stretch);
    match page {
        RoomSettingsPage::General => form
            .child(name_section(ui, t, panel, settings))
            .child(topic_section(ui, t, panel, settings))
            .child(avatar_section(ui, t, panel, settings)),
        RoomSettingsPage::Access => {
            let form = form.child(join_section(ui, t, key, settings));
            // A space has no messages: nothing to read back.
            if panel.space {
                form
            } else {
                form.child(history_section(ui, t, panel, settings))
            }
        }
        RoomSettingsPage::Addresses => form
            .child(alias_section(ui, t, panel, settings))
            .child(directory_section(ui, t, panel, settings)),
        RoomSettingsPage::Messages => form
            .child(encryption_section(ui, t, panel, settings))
            // The user's own notifications are not the room's: they come behind a rule,
            // apart from what changes the room for everybody.
            .child(schnellui::widgets::Divider::new())
            .child(entering_saves(ui, notify_section(ui, key))),
    }
}

/// The row of tabs over the pages, with `shown` marked: the accent bar under it and its
/// words in the text color, the others' in the muted ink. A rule runs under the whole row,
/// so the bar stands on it.
fn tabs(ui: &Ui, t: &Theme, pages: &[RoomSettingsPage], shown: RoomSettingsPage) -> AnyView {
    let mut bar = TabBar::new().gap(space::none());
    for &page in pages {
        let on = page == shown;
        let pick_ui = ui.clone();
        let tab = Tab::new(ui.t(page.label_id()))
            .appearance(TabAppearance::Underline)
            .selected(on)
            .indicator(t.accent, crate::theme::dialog_tab_mark())
            .text_size(text::body())
            .padding_h(space::m())
            .min_height(size::field())
            .on_select(move || pick_ui.show_room_settings_page(page));
        let ink = if on { t.text } else { t.text_muted };
        bar = bar.child(schnellui::widgets::ThemeProvider::new(
            Theme { text: ink, ..*t },
            boxed(AnyViewRef::new(ui.kept_ref(page.focus_key()), tab)),
        ));
    }
    boxed(
        Column::new()
            .gap(space::none())
            .align(Align::Stretch)
            .child(with_label(bar, ui.t("room_settings.pages")))
            .child(schnellui::widgets::Divider::new()),
    )
}

/// The dialog's foot: how the changes stand at the left, Done at the right. Every setting
/// saves on its own, so there is nothing to save or drop here: Done closes. Before the
/// settings are there, Cancel is the way out.
fn footer(ui: &Ui, t: &Theme, key: &RoomSettingsKey) -> AnyView {
    let close_ui = ui.clone();
    let loading = key.panel.settings.is_none();
    // While a change failed, closing drops it, and the button says so: Done read as if it
    // kept the change after all.
    let failed = !key.panel.errors.is_empty();
    let button = if loading {
        boxed(cancel_button(ui.t("dialog.cancel")).on_click(move || close_ui.close_room_settings()))
    } else {
        let id = if failed {
            "room_settings.discard_close"
        } else {
            "room_settings.done"
        };
        boxed(button(ui.t(id)).on_click(move || close_ui.close_room_settings()))
    };
    // The state keeps its own width while it fits and wraps in what Done leaves when it does
    // not, so a long one does not push Done out of the dialog.
    let state = (!loading).then(|| {
        boxed(
            Flex::new()
                .shrink(SHRINK)
                .min_width(space::none())
                .child(save_state(ui, t, key)),
        )
    });
    entering_saves(ui, dialog_footer(dialog_body(), state, vec![button]))
}

/// Whether the changes went through, in the foot where the eye looks before Done: a
/// change that failed, one on its way, all saved, or before any change that they save on
/// their own. A small Saved beside one caption was missed, and Done alone left the user
/// unsure whether anything was kept. Beside a failure the button reads Discard and close,
/// so closing does not read as saving the change.
fn save_state(ui: &Ui, t: &Theme, key: &RoomSettingsKey) -> AnyView {
    let panel = &key.panel;
    if !panel.errors.is_empty() {
        return error_line(t, &ui.t("room_settings.state_failed"));
    }
    if !panel.saving.is_empty() {
        return super::common::loading_line(t, ui.t("room_settings.state_saving"));
    }
    let muted = t.text_muted;
    if key.saved.is_empty() {
        return boxed(
            Text::new(ui.t("room_settings.state_idle"))
                .size(text::body())
                .role(Role::Status)
                .reactive_attr(Attribute::Color, move || muted),
        );
    }
    boxed(
        Row::new()
            .gap(space::xs())
            .align(Align::Center)
            .min_height(size::status_line())
            .child(
                schnellui_icons_md::MdIcon::outlined(
                    "check",
                    schnellui_icons_md::outlined::ICON_CHECK,
                )
                .size(size::glyph_small())
                .color(t.positive),
            )
            .child(
                Text::new(ui.t("room_settings.state_saved"))
                    .size(text::body())
                    .role(Role::Status)
                    .reactive_attr(Attribute::Color, move || muted),
            ),
    )
}

/// `view`, a part of the dialog that is for no field of its own: the keyboard going into it
/// has left the name or the topic, which save then.
fn entering_saves(ui: &Ui, view: AnyView) -> AnyView {
    let ui = ui.clone();
    boxed(FocusWithin::new(view).on_change(move |inside| {
        if inside {
            ui.room_settings_entered(None);
        }
    }))
}

/// The warning over the settings before encryption goes on: what changes and that it stays.
pub(super) fn encryption_dialog(ui: &Ui, t: &Theme) -> AnyView {
    let (yes_ui, no_ui, dismiss_ui) = (ui.clone(), ui.clone(), ui.clone());
    let body = Column::new()
        .align(Align::Stretch)
        .gap(space::m())
        .width(dialog_body())
        // The tinted card with the words in the body color, as the leave dialogs warn: a
        // paragraph all in amber was hard to read.
        .child(super::common::warning_panel(
            t,
            ui.t("room_settings.encrypt_warning"),
        ))
        .child(dialog_footer(
            dialog_body(),
            None,
            vec![
                boxed(
                    cancel_button(ui.t("dialog.cancel"))
                        .on_click(move || no_ui.ask_room_encryption(false)),
                ),
                // In the caution's amber, as the warning over it: the step cannot be taken
                // back, and the accent's blue said it was one more everyday choice.
                boxed(caution_confirm(
                    t,
                    button(ui.t("room_settings.encrypt_confirm")).on_click(move || {
                        yes_ui.change_room_setting(SettingChange::EnableEncryption)
                    }),
                )),
            ],
        ));
    super::common::dialog_frame(
        ui,
        t,
        ui.t("room_settings.encrypt_title"),
        body,
        move || dismiss_ui.ask_room_encryption(false),
    )
}

/// `button` filled with the caution's amber, for a step that cannot be undone but takes
/// nothing away.
fn caution_confirm(t: &Theme, button: impl schnellui::widgets::View) -> AnyView {
    let (fill, ink) = crate::theme::strong_fill(crate::theme::caution(t));
    boxed(schnellui::widgets::ThemeProvider::new(
        Theme {
            accent: fill,
            on_accent: ink,
            ..*t
        },
        boxed(button),
    ))
}

/// A section: its name, its controls, and the saving or error line of its field.
fn section(
    ui: &Ui,
    t: &Theme,
    panel: &RoomSettingsPanel,
    field: SettingsField,
    label: String,
    body: AnyView,
) -> AnyView {
    // Whether a change is on its way, went through or failed, the foot says, once for the
    // whole dialog: a Saving beside one caption and an error beside another were two states
    // at once. A refusal still stands under its own field, which it is about.
    let mut head = Row::new()
        .gap(space::xs())
        .align(Align::Center)
        .min_height(size::status_line());
    // A lock before the caption of a setting the user may not change, which the note over
    // the tabs explains.
    if locked(panel, field) {
        head = head.child(
            schnellui_icons_md::MdIcon::outlined("lock", schnellui_icons_md::outlined::ICON_LOCK)
                .size(size::glyph_small())
                .color(t.text_muted),
        );
    }
    head = head.child(
        Flex::new()
            .grow(GROW)
            .shrink(SHRINK)
            .basis(space::none())
            .min_width(space::none())
            .child(label_line(label)),
    );
    let mut column = Column::new()
        .gap(space::xs())
        .align(Align::Stretch)
        .child(head)
        .child(body);
    if let Some(error) = panel.errors.get(&field) {
        // The server's "not allowed" names no cause. Here the cause is known: the user's
        // power level in the room is below what the change needs.
        let said = if forbidden(error) {
            words(
                ui,
                panel,
                "room_settings.forbidden",
                "room_settings.forbidden_space",
            )
        } else {
            ui.why(error)
        };
        // A refused name or topic stays in its field, so Enter can send it again. Undo puts
        // the room's value back, so the field does not keep words the room does not have.
        let typed = {
            let drafts = ui.inner.room_settings_drafts.borrow();
            match field {
                SettingsField::Name => drafts.name.is_some(),
                SettingsField::Topic => drafts.topic.is_some(),
                _ => false,
            }
        };
        if typed {
            // The refusal takes the field's whole width, so it reads in one line, and the
            // way back from it stands under it at the field's right end, where the buttons
            // beside fields stand. Beside the words the button squeezed them into a narrow
            // column of two lines.
            let (undo_ui, name) = (ui.clone(), field == SettingsField::Name);
            column = column.child(error_line(t, &said)).child(
                Row::new().justify(schnellui::widgets::Justify::End).child(
                    button(ui.t("room_settings.undo"))
                        .appearance(schnellui::widgets::ButtonAppearance::Outline)
                        .on_click(move || undo_ui.undo_room_draft(name)),
                ),
            );
        } else {
            column = column.child(error_line(t, &said));
        }
    }
    // The name and the topic save when the keyboard leaves them. Going into another section
    // says so too: a field whose dialog was built again while it had the keyboard does not
    // know that it holds it.
    let focus_ui = ui.clone();
    boxed(FocusWithin::new(column).on_change(move |inside| {
        if inside {
            focus_ui.room_settings_entered(Some(field));
        }
    }))
}

/// Whether the server refused because the user may not do it: the plain refusal, or the
/// server's M_FORBIDDEN in whatever message carries it.
pub(super) fn forbidden(message: &gacast_core::Message) -> bool {
    matches!(message.id(), "err.forbidden" | "err.code.M_FORBIDDEN")
        || message.args().iter().any(|(_, arg)| match arg {
            gacast_core::Arg::Text(raw) => raw.contains("M_FORBIDDEN"),
            gacast_core::Arg::Message(inner) => forbidden(inner),
            gacast_core::Arg::Count(_) => false,
        })
}

/// Whether the user's power level lets them change `field` at all, whatever the room holds
/// now: encryption that is on already is not locked for an admin.
fn power_allows(settings: &RoomSettings, field: SettingsField) -> bool {
    let p = &settings.power;
    match field {
        SettingsField::Name => p.name,
        SettingsField::Topic => p.topic,
        SettingsField::Avatar => p.avatar,
        SettingsField::JoinRule => p.join_rule,
        SettingsField::History => p.history,
        SettingsField::Aliases => p.aliases,
        SettingsField::Encryption => p.encryption,
        SettingsField::Directory => p.directory,
    }
}

/// Whether the user may change `field` now: their power level allows it, no change of it is
/// on its way, and the server did not refuse one as not allowed.
fn may(panel: &RoomSettingsPanel, field: SettingsField) -> bool {
    panel.can_change(field) && !refused(panel, field)
}

/// Whether the server refused the last change of `field` because the user may not make it.
fn refused(panel: &RoomSettingsPanel, field: SettingsField) -> bool {
    panel.errors.get(&field).is_some_and(forbidden)
}

/// Whether the user's power level keeps `field` out of reach: it wears a lock and the note
/// over the tabs counts it. A refusal by the server does not lock it; its error says why.
fn locked(panel: &RoomSettingsPanel, field: SettingsField) -> bool {
    panel
        .settings
        .as_ref()
        .is_some_and(|s| !power_allows(s, field))
}

/// The note over the tabs when the user may not change some of the settings: that nothing
/// may be changed, or that the ones with a lock may not. Shown before anything is typed, so
/// a locked setting is not found out by a refusal.
fn rights_note(
    ui: &Ui,
    t: &Theme,
    panel: &RoomSettingsPanel,
    settings: &RoomSettings,
) -> Option<AnyView> {
    let mut fields = vec![
        SettingsField::Name,
        SettingsField::Topic,
        SettingsField::Avatar,
        SettingsField::JoinRule,
        SettingsField::Aliases,
        SettingsField::Directory,
    ];
    if !panel.space {
        fields.extend([SettingsField::History, SettingsField::Encryption]);
    }
    let shut = fields.iter().filter(|f| locked(panel, **f)).count();
    if shut == 0 {
        return None;
    }
    let all = shut == fields.len() && settings.power == gacast_core::SettingsPower::default();
    Some(read_only_note(
        t,
        if all {
            words(
                ui,
                panel,
                "room_settings.no_rights",
                "room_settings.no_rights_space",
            )
        } else {
            words(
                ui,
                panel,
                "room_settings.some_rights",
                "room_settings.some_rights_space",
            )
        },
    ))
}

/// The line over a dialog the user may only read: a lock and why nothing can be changed. It
/// stands on the muted ground inside the outline every field has, so it reads as the state of
/// the whole dialog and not as one more hint under a field: the pale ground alone barely
/// stood off the dialog's white.
fn read_only_note(t: &Theme, words: String) -> AnyView {
    let (muted, ink) = (t.text_muted, t.text);
    boxed(
        super::common::inset_panel(t)
            .outline(t.outline)
            .radius(size::ROW_RADIUS)
            .padding(space::s())
            .child(
                Row::new()
                    .gap(space::s())
                    .align(Align::Start)
                    .child(
                        schnellui_icons_md::MdIcon::outlined(
                            "lock",
                            schnellui_icons_md::outlined::ICON_LOCK,
                        )
                        .size(size::glyph_small())
                        .color(muted),
                    )
                    .child(
                        Flex::new()
                            .grow(GROW)
                            .shrink(SHRINK)
                            .basis(space::none())
                            .min_width(space::none())
                            .child(
                                Text::new(words)
                                    .size(text::body())
                                    .wrap(WrapMode::Word)
                                    .reactive_attr(Attribute::Color, move || ink),
                            ),
                    ),
            ),
    )
}

/// `view` disabled unless `on`.
fn enabled_if(view: impl schnellui::widgets::View, on: bool) -> AnyView {
    boxed(view.reactive_attr(Attribute::Disabled, move || !on))
}

/// A field for the name (`name`) or the topic. It keeps the keyboard when the dialog is built
/// again. What is typed saves on Enter or when the field loses the keyboard, the way a radio
/// saves when it is picked; the section shows Saving, or the refusal and Undo. The field stays
/// open while its words are on their way, so Enter does not take the keyboard out of it.
fn text_field(
    ui: &Ui,
    kept: &str,
    name: bool,
    label: String,
    value: &str,
    allowed: bool,
    input: impl FnMut(&str) + 'static,
) -> AnyView {
    let setting = if name {
        SettingsField::Name
    } else {
        SettingsField::Topic
    };
    // A refused change stays in the field as typed, in its usual fill with the error edge,
    // the reason and Undo under it: greyed and locked, it read as a field that had broken,
    // not as a change that did not go through.
    let refused = ui.with_state(|s| {
        s.room_settings
            .as_ref()
            .is_some_and(|p| p.errors.contains_key(&setting))
    });
    // Someone who may not change it reads it: plain words, not a grey field that never
    // wakes up.
    if !allowed {
        let shown = if value.is_empty() {
            ui.t("room_settings.unset")
        } else {
            value.to_owned()
        };
        // The words are heard with what they are, as the choices read only are.
        let heard = format!("{label}: {shown}");
        return boxed(with_label(super::common::body_wrapped(shown), heard));
    }
    // A refused value keeps the error edge of the field, so the red line under it reads as
    // about this field and not the section's.
    let submit_ui = ui.clone();
    let field = with_label(
        TextInput::new(value)
            .invalid(refused)
            .text_size(text::body())
            .height(size::field())
            .on_input(input)
            .on_submit(move || submit_ui.save_room_field(name, true)),
        label,
    );
    let focus_ui = ui.clone();
    boxed(
        FocusWithin::new(AnyViewRef::new(ui.kept_ref(kept), field)).on_change(move |inside| {
            focus_ui.room_field_focus(name, inside);
        }),
    )
}

/// The field for a new address with its Add button beside it, which adds it at once. `hint`
/// shows in the empty field: an address that would suit the room.
fn alias_row(
    ui: &Ui,
    hint: String,
    value: &str,
    on: bool,
    input: impl FnMut(&str) + 'static,
) -> AnyView {
    let (add_ui, submit_ui) = (ui.clone(), ui.clone());
    let label = ui.t("room_settings.new_alias");
    let field = with_label(
        TextInput::new(value)
            .hint(hint)
            .text_size(text::body())
            .height(size::field())
            .on_input(input)
            .on_submit(move || {
                if on {
                    submit_ui.add_room_alias();
                }
            })
            .reactive_attr(Attribute::Disabled, move || !on),
        label,
    );
    boxed(
        Row::new()
            .gap(space::s())
            .align(Align::Center)
            // The field takes what Add leaves, out to the form's edge.
            .child(
                Flex::new()
                    .grow(GROW)
                    .shrink(SHRINK)
                    .basis(space::none())
                    .min_width(space::none())
                    .child(AnyViewRef::new(ui.kept_ref("room-settings/alias"), field)),
            )
            .child(
                button(ui.t("room_settings.add_alias"))
                    .appearance(ButtonAppearance::Outline)
                    .width(crate::theme::dialog_form_save())
                    .side_pad(space::s())
                    .on_click(move || {
                        if on {
                            add_ui.add_room_alias();
                        }
                    })
                    .reactive_attr(Attribute::Disabled, move || !on),
            ),
    )
}

/// The local part of an address made from `name`: lowercase letters and digits, the rest
/// one dash. "Rust Lang" gives "rust-lang". Empty when nothing of the name is left.
fn alias_from(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_owned()
}

fn name_section(ui: &Ui, t: &Theme, panel: &RoomSettingsPanel, s: &RoomSettings) -> AnyView {
    let value = ui
        .inner
        .room_settings_drafts
        .borrow()
        .name
        .clone()
        .unwrap_or_else(|| s.name.clone());
    let input_ui = ui.clone();
    let row = text_field(
        ui,
        "room-settings/name",
        true,
        words(ui, panel, "room_settings.name", "room_settings.name_space"),
        &value,
        panel.allowed(SettingsField::Name),
        move |v| input_ui.edit_room_settings(|d| d.name = Some(v.to_owned())),
    );
    section(
        ui,
        t,
        panel,
        SettingsField::Name,
        words(ui, panel, "room_settings.name", "room_settings.name_space"),
        row,
    )
}

fn topic_section(ui: &Ui, t: &Theme, panel: &RoomSettingsPanel, s: &RoomSettings) -> AnyView {
    let value = ui
        .inner
        .room_settings_drafts
        .borrow()
        .topic
        .clone()
        .unwrap_or_else(|| s.topic.clone());
    let input_ui = ui.clone();
    let row = text_field(
        ui,
        "room-settings/topic",
        false,
        ui.t("room_settings.topic"),
        &value,
        panel.allowed(SettingsField::Topic),
        move |v| input_ui.edit_room_settings(|d| d.topic = Some(v.to_owned())),
    );
    section(
        ui,
        t,
        panel,
        SettingsField::Topic,
        ui.t("room_settings.topic"),
        row,
    )
}

fn avatar_section(ui: &Ui, t: &Theme, panel: &RoomSettingsPanel, s: &RoomSettings) -> AnyView {
    let on = may(panel, SettingsField::Avatar);
    let (pick_ui, remove_ui) = (ui.clone(), ui.clone());
    // The picture itself, as the room list shows it, not words that say there is one. Until
    // its pixels are in, the initials on the room's color stand in.
    // A space's picture is the one its rail entry has, which is loaded already.
    let face = s.avatar.as_ref().map(|mxc| {
        let pixels = ui
            .with_state(|st| {
                st.spaces
                    .iter()
                    .find(|space| space.id == panel.room)
                    .and_then(|space| space.avatar.as_ref())
                    .and_then(|picture| picture.thumbnail.clone())
            })
            .or_else(|| ui.avatar_pixels(Some(mxc)));
        super::common::face(
            t,
            pixels.as_ref(),
            panel.room.as_str(),
            &s.name,
            size::message_avatar(),
        )
    });
    let none = words(
        ui,
        panel,
        "room_settings.avatar_none",
        "room_settings.avatar_none_space",
    );
    let mut row = Row::new()
        .gap(space::s())
        .align(Align::Center)
        .child(enabled_if(
            button(ui.t("room_settings.upload_avatar"))
                .appearance(ButtonAppearance::Outline)
                .on_click(move || {
                    if on {
                        pick_ui.pick_room_avatar();
                    }
                }),
            on,
        ));
    // With no picture there is nothing to remove: a dead Remove beside the words that say so
    // only asked to be tried.
    if s.avatar.is_some() {
        row = row.child(enabled_if(
            button(ui.t("room_settings.remove_avatar"))
                .appearance(ButtonAppearance::Outline)
                .on_click(move || {
                    if on {
                        remove_ui.change_room_setting(SettingChange::Avatar(None));
                    }
                }),
            on,
        ));
    }
    // Only a user who may change the picture gets the buttons, beside the picture.
    let mut body = Row::new().gap(space::m()).align(Align::Center);
    body = match face {
        Some(face) => body.child(face),
        None => body.child(muted(t, none)),
    };
    let body: AnyView = if on {
        if s.avatar.is_some() {
            boxed(body.child(row))
        } else {
            // No picture: the words over the buttons, as a picture would stand beside them.
            boxed(
                Column::new()
                    .gap(space::xs())
                    .align(Align::Start)
                    .child(body)
                    .child(row),
            )
        }
    } else {
        boxed(body)
    };
    section(
        ui,
        t,
        panel,
        SettingsField::Avatar,
        ui.t("room_settings.avatar"),
        body,
    )
}

/// One radio of a list.
struct Pick {
    label: String,
    /// Muted words after the label that say what the choice means, as New room has them.
    hint: Option<String>,
    on: bool,
    pick: Box<dyn Fn() + 'static>,
}

/// A radio list, or the chosen one's words unless `enabled`. The layout is the one of
/// `common::radio_list_keyed`: the marks in one column over the labels, one group.
fn radios(ui: &Ui, group: &str, label: String, enabled: bool, picks: Vec<Pick>) -> AnyView {
    // A user who may not change it reads the choice as words, as the name and topic are:
    // a group of dead radios looked like a form that does not work.
    if !enabled {
        let chosen = picks
            .iter()
            .find(|p| p.on)
            .map_or_else(|| ui.t("room_settings.unset"), |p| p.label.clone());
        return boxed(with_label(
            super::common::body_wrapped(chosen.clone()),
            format!("{label}: {chosen}"),
        ));
    }
    let rows = picks.len();
    let mut marks = Column::new().align(Align::Stretch);
    let mut labels = Column::new().align(Align::Start);
    for p in picks {
        let (pick, on) = (p.pick, p.on);
        let radio = Radio::new(on)
            .name(p.label.clone())
            .arrows_select(false)
            .row(size::radio_row())
            .on_select(move || {
                if !on {
                    pick();
                }
            });
        marks = marks.child(AnyViewRef::new(
            ui.kept_ref(&format!("{group}/{}", p.label)),
            radio,
        ));
        let mut line = Row::new()
            .height(size::radio_row())
            .gap(space::s())
            .align(Align::Center)
            .child(Text::new(p.label).size(text::body()));
        if let Some(hint) = p.hint {
            line = line.child(super::common::themed(move |t| muted(t, hint.clone())));
        }
        labels = labels.child(line);
    }
    let labels = Pad::insets(EdgeInsets {
        left: size::RADIO + space::s(),
        ..EdgeInsets::default()
    })
    .child(labels);
    // Inset as every other radio list is, so the dots of New room, Roles and these line
    // up: the room the row's wash takes before the dot at both ends.
    boxed(with_role(
        with_label(
            Row::new()
                .child(Column::new().width(space::s()))
                .child(
                    schnellui::widgets::Flex::new()
                        .grow(crate::theme::GROW)
                        .basis(space::none())
                        .child(
                            Stack::new()
                                .fill()
                                .height(size::radio_row() * rows as f32)
                                .child(labels)
                                .child(marks),
                        ),
                )
                .child(Column::new().width(space::s())),
            label,
        ),
        Role::Group,
    ))
}

fn join_section(ui: &Ui, t: &Theme, key: &RoomSettingsKey, s: &RoomSettings) -> AnyView {
    let panel = &key.panel;
    let on = may(panel, SettingsField::JoinRule);
    let pick = |rule: JoinRule| -> Box<dyn Fn()> {
        let ui = ui.clone();
        Box::new(move || ui.change_room_setting(SettingChange::JoinRule(rule.clone())))
    };
    let restricted_now = matches!(s.join_rule, JoinRule::Restricted(_));
    let space_name = key
        .space
        .as_ref()
        .and_then(|p| key.spaces.iter().find(|(id, _)| id == p))
        .map(|(_, name)| name.clone());
    let mut picks = vec![Pick {
        label: ui.t("room_settings.join_invite"),
        hint: Some(ui.t("create.room.access_private_about")),
        on: s.join_rule == JoinRule::Invite,
        pick: pick(JoinRule::Invite),
    }];
    let offer_space = key.restricted && !key.spaces.is_empty();
    if offer_space || restricted_now {
        // Read only, the rule names its space in the same words, so no second caption with
        // its own size stands under it.
        let label = match (&space_name, panel.allowed(SettingsField::JoinRule)) {
            (Some(space), false) => ui.f("room_settings.join_space_named", &[("space", space)]),
            _ => ui.t("room_settings.join_space"),
        };
        picks.push(Pick {
            label,
            hint: Some(ui.t("create.room.access_space_about")),
            on: restricted_now,
            pick: pick(JoinRule::Restricted(key.space.clone())),
        });
    }
    if key.knock || s.join_rule == JoinRule::Knock {
        picks.push(Pick {
            label: ui.t("room_settings.join_knock"),
            hint: Some(ui.t("create.room.access_knock_about")),
            on: s.join_rule == JoinRule::Knock,
            pick: pick(JoinRule::Knock),
        });
    }
    picks.push(Pick {
        label: ui.t("room_settings.join_public"),
        hint: Some(ui.t("create.room.access_public_about")),
        on: s.join_rule == JoinRule::Public,
        pick: pick(JoinRule::Public),
    });
    let mut column = Column::new()
        .gap(space::s())
        .align(Align::Stretch)
        .child(radios(
            ui,
            "room-settings-join",
            ui.t("room_settings.join"),
            on,
            picks,
        ));
    // The space only counts while Space members is the rule: under another rule the
    // dropdown asked a question that changed nothing, so it shows with that rule alone.
    // Someone who may not change the rule reads the space in the rule's own line.
    if offer_space && restricted_now && panel.allowed(SettingsField::JoinRule) {
        // What the dropdown picks, in its caption: "Space" alone did not say what the choice
        // was for. It stands in under the radios' words, as part of the Space members choice
        // it only shows with, so it needs no line that says when it counts.
        column = column.child(
            Pad::insets(EdgeInsets {
                left: crate::theme::radio_text_indent(),
                ..EdgeInsets::default()
            })
            // As `captioned` lays it out, but stretched, so the dropdown ends at the form's
            // edge with the fields.
            .child(
                Pad::insets(EdgeInsets {
                    top: space::xs(),
                    ..EdgeInsets::default()
                })
                .child(
                    Column::new()
                        .gap(space::xs())
                        .align(Align::Stretch)
                        .child(super::common::caption(ui.t("room_settings.space")))
                        .child(space_dropdown(ui, key, on && key.restricted)),
                ),
            ),
        );
    }
    if s.join_rule == JoinRule::Other {
        column = column.child(muted_wrapped(t, ui.t("room_settings.join_other")));
    }
    section(
        ui,
        t,
        panel,
        SettingsField::JoinRule,
        ui.t("room_settings.join"),
        boxed(column),
    )
}

/// The space the restricted rule names. A pick while the rule is restricted changes the rule.
fn space_dropdown(ui: &Ui, key: &RoomSettingsKey, on: bool) -> AnyView {
    let toggle_ui = ui.clone();
    let current = key
        .space
        .as_ref()
        .and_then(|p| key.spaces.iter().find(|(id, _)| id == p))
        .map_or_else(String::new, |(_, name)| name.clone());
    let restricted = matches!(
        key.panel.settings.as_ref().map(|s| &s.join_rule),
        Some(JoinRule::Restricted(_))
    );
    let mut dropdown = Dropdown::new(ui.t("room_settings.space"))
        .open(key.spaces_open && on)
        .text_size(text::body())
        .min_height(size::field())
        .placeholder(current)
        .on_toggle(move || {
            if on {
                toggle_ui.edit_room_settings(|d| d.spaces_open = !d.spaces_open);
            }
        });
    for (id, name) in &key.spaces {
        let (pick_ui, pick) = (ui.clone(), id.clone());
        dropdown = dropdown.option(
            DropdownOption::new(name.clone())
                .selected(key.space.as_ref() == Some(id))
                .on_select(move || {
                    pick_ui.edit_room_settings(|d| {
                        d.space = Some(pick.clone());
                        d.spaces_open = false;
                    });
                    if restricted {
                        pick_ui.change_room_setting(SettingChange::JoinRule(JoinRule::Restricted(
                            Some(pick.clone()),
                        )));
                    }
                }),
        );
    }
    enabled_if(
        DropdownRef(dropdown, ui.kept_ref("room-settings/space")),
        on,
    )
}

/// The room's notification mode. Anyone may change their own, so it is never disabled.
fn notify_section(ui: &Ui, key: &RoomSettingsKey) -> AnyView {
    use gacast_core::NotificationMode::{AllMessages, MentionsAndKeywords, Mute};
    let room = key.panel.room.clone();
    let picks = [
        (None, "rooms.notify.default"),
        (Some(AllMessages), "rooms.notify.all"),
        (Some(MentionsAndKeywords), "rooms.notify.mentions"),
        (Some(Mute), "rooms.notify.mute"),
    ]
    .into_iter()
    .map(|(mode, id)| {
        let (pick_ui, room) = (ui.clone(), room.clone());
        Pick {
            label: ui.t(id),
            hint: None,
            on: key.notify_mode == mode,
            pick: Box::new(move || {
                pick_ui.dispatch(gacast_core::Command::SetRoomNotificationMode {
                    room: room.clone(),
                    mode,
                });
            }),
        }
    })
    .collect();
    let label = ui.t("room_settings.notifications");
    let list = radios(ui, "room-settings-notify", label.clone(), true, picks);
    boxed(
        Column::new()
            .gap(space::xs())
            .align(Align::Stretch)
            .child(label_line(label))
            .child(list),
    )
}

fn history_section(ui: &Ui, t: &Theme, panel: &RoomSettingsPanel, s: &RoomSettings) -> AnyView {
    let on = may(panel, SettingsField::History);
    let picks = [
        (HistoryVisibility::Shared, "room_settings.history_shared"),
        (HistoryVisibility::Invited, "room_settings.history_invited"),
        (HistoryVisibility::Joined, "room_settings.history_joined"),
        (
            HistoryVisibility::WorldReadable,
            "room_settings.history_world",
        ),
    ]
    .into_iter()
    .map(|(h, id)| {
        let pick_ui = ui.clone();
        Pick {
            label: ui.t(id),
            hint: None,
            on: s.history == h,
            pick: Box::new(move || pick_ui.change_room_setting(SettingChange::History(h))),
        }
    })
    .collect();
    let list = radios(
        ui,
        "room-settings-history",
        ui.t("room_settings.history"),
        on,
        picks,
    );
    section(
        ui,
        t,
        panel,
        SettingsField::History,
        ui.t("room_settings.history"),
        list,
    )
}

fn alias_section(ui: &Ui, t: &Theme, panel: &RoomSettingsPanel, s: &RoomSettings) -> AnyView {
    let on = may(panel, SettingsField::Aliases);
    let mut column = Column::new().gap(space::xs()).align(Align::Stretch);
    let all = s.aliases();
    if all.is_empty() {
        column = column.child(muted(
            t,
            words(
                ui,
                panel,
                "room_settings.no_aliases",
                "room_settings.no_aliases_space",
            ),
        ));
    }
    for alias in all {
        let main = s.canonical_alias.as_deref() == Some(alias.as_str());
        let (main_ui, remove_ui, a, b) = (ui.clone(), ui.clone(), alias.clone(), alias.clone());
        let mut row = Row::new().gap(space::s()).align(Align::Center).child(
            Flex::new()
                .grow(GROW)
                .shrink(SHRINK)
                .basis(space::none())
                .min_width(space::none())
                .child(
                    Text::new(alias.clone())
                        .size(text::body())
                        .wrap(WrapMode::Word),
                ),
        );
        // A member who may not change the addresses reads them, with no buttons. The main
        // one has a pill, a state and not an action: as muted words beside Remove, the two
        // could not be told apart.
        if main {
            row = row.child(super::explore::pill(
                t,
                t.accent,
                ui.t("room_settings.main_alias"),
            ));
        } else if on {
            // The row names the address: the button says what it does, and its accessible
            // name says to which address.
            row = row.child(with_label(
                // Outlined, as Upload picture is: a bare link read as words beside the pill.
                enabled_if(
                    button(ui.t("room_settings.make_main_short"))
                        .appearance(ButtonAppearance::Outline)
                        .on_click(move || {
                            if on {
                                main_ui.change_room_setting(SettingChange::SetCanonical(Some(
                                    a.clone(),
                                )));
                            }
                        }),
                    on,
                ),
                ui.f("room_settings.make_main", &[("alias", &alias)]),
            ));
        }
        if !on {
            column = column.child(row);
            continue;
        }
        // In the attention color, as every action that takes something away.
        row = row.child(with_label(
            enabled_if(
                super::common::danger(
                    t,
                    button(ui.t("room_settings.remove_short")).on_click(move || {
                        if on {
                            remove_ui.change_room_setting(SettingChange::RemoveAlias(b.clone()));
                        }
                    }),
                ),
                on,
            ),
            ui.f("room_settings.remove_alias", &[("alias", &alias)]),
        ));
        column = column.child(row);
    }
    if !on {
        return section(
            ui,
            t,
            panel,
            SettingsField::Aliases,
            ui.t("room_settings.aliases"),
            boxed(column),
        );
    }
    let draft = ui.inner.room_settings_drafts.borrow().alias.clone();
    let input_ui = ui.clone();
    let suggested = Some(alias_from(&s.name))
        .filter(|a| !a.is_empty())
        .unwrap_or_else(|| ui.t("room_settings.alias_hint"));
    // The whole address the field makes stands under it, "#" and server and all, and follows
    // what is typed, as the sign-up's user id does: the field holds only the middle part, and
    // a rule of allowed signs under it read as punctuation.
    let typed = ui.inner.sig.alias_draft;
    typed.set(draft.trim().to_owned());
    let (said_ui, server, example, ink) = (
        ui.clone(),
        s.server.clone(),
        suggested.clone(),
        t.text_muted,
    );
    column = column
        .child(alias_row(ui, suggested, &draft, on, move |v| {
            input_ui.edit_room_settings(|d| v.clone_into(&mut d.alias));
            typed.set(v.trim().to_owned());
        }))
        .child(
            Text::dynamic(move || {
                let local = typed.get();
                if local.is_empty() {
                    said_ui.f(
                        "room_settings.alias_example",
                        &[("address", &format!("#{example}:{server}"))],
                    )
                } else {
                    said_ui.f(
                        "room_settings.alias_typed",
                        &[("address", &format!("#{local}:{server}"))],
                    )
                }
            })
            .size(text::body())
            .wrap(WrapMode::Word)
            .reactive_attr(Attribute::Color, move || ink),
        );
    section(
        ui,
        t,
        panel,
        SettingsField::Aliases,
        ui.t("room_settings.aliases"),
        boxed(column),
    )
}

fn directory_section(ui: &Ui, t: &Theme, panel: &RoomSettingsPanel, s: &RoomSettings) -> AnyView {
    let on = may(panel, SettingsField::Directory);
    // A member who may not change it reads where the room is listed, as the other settings
    // read: a switch that does not move looked like a live one.
    if !on {
        let words = ui.t(if s.published.unwrap_or(false) {
            "room_settings.published"
        } else {
            "room_settings.not_published"
        });
        return section(
            ui,
            t,
            panel,
            SettingsField::Directory,
            ui.t("room_settings.publish"),
            boxed(with_label(
                super::common::body_wrapped(words.clone()),
                format!("{}: {words}", ui.t("room_settings.publish")),
            )),
        );
    }
    let toggle_ui = ui.clone();
    let switch = with_label(
        Switch::new(s.published.unwrap_or(false))
            .on_toggle(move |v| {
                if on {
                    toggle_ui.change_room_setting(SettingChange::Published(v));
                }
            })
            .reactive_attr(Attribute::Disabled, move || !on),
        ui.t("room_settings.publish"),
    );
    let row = Row::new()
        .gap(space::m())
        .align(Align::Center)
        .child(AnyViewRef::new(
            ui.kept_ref("room-settings/publish"),
            switch,
        ))
        .child(
            Flex::new()
                .grow(GROW)
                .shrink(SHRINK)
                .basis(space::none())
                .min_width(space::none())
                .child(muted_wrapped(
                    t,
                    words(
                        ui,
                        panel,
                        "room_settings.publish_about",
                        "room_settings.publish_about_space",
                    ),
                )),
        );
    section(
        ui,
        t,
        panel,
        SettingsField::Directory,
        ui.t("room_settings.publish"),
        boxed(row),
    )
}

fn encryption_section(ui: &Ui, t: &Theme, panel: &RoomSettingsPanel, s: &RoomSettings) -> AnyView {
    let body = if s.encrypted {
        muted_wrapped(t, ui.t("room_settings.encrypted"))
    } else {
        let on = may(panel, SettingsField::Encryption);
        let ask_ui = ui.clone();
        boxed(
            Column::new()
                .gap(space::xs())
                .align(Align::Start)
                .child(muted_wrapped(t, ui.t("room_settings.not_encrypted")))
                .child(enabled_if(
                    button(ui.t("room_settings.encrypt"))
                        .appearance(ButtonAppearance::Outline)
                        .on_click(move || {
                            if on {
                                ask_ui.ask_room_encryption(true);
                            }
                        }),
                    on,
                )),
        )
    };
    section(
        ui,
        t,
        panel,
        SettingsField::Encryption,
        ui.t("room_settings.encryption"),
        body,
    )
}
