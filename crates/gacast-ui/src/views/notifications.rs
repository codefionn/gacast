//! Settings, Notifications: the account defaults for direct messages and group rooms, the
//! `@room` switch and the keyword list. Every control sends its command and the page shows
//! the server's rules once the adapter reports them back, so a change that fails springs
//! back instead of showing a setting the server does not have.

use gacast_core::{Command, NotificationMode, PushRules};
use schnellui::widgets::{Align, AnyView, Column, Row, Switch, Text, Theme};
use schnellui_icons_md::{MdIcon, outlined};

use super::common::{
    Choice, boxed, button, field_input, icon_button, muted_wrapped, radio_list_keyed,
    settings_card, themed, with_label,
};
use crate::theme::{space, text};
use crate::ui::{AnyViewRef, NotificationsKey, Ui};

/// Names the tests click and read.
pub mod names {
    /// The page title.
    pub const PAGE: &str = "Notifications";
    /// The radio list of the direct message default.
    pub const DM: &str = "Direct messages";
    /// The radio list of the group room default.
    pub const GROUP: &str = "Group rooms";
    /// The radios of both lists.
    pub const DM_ALL: &str = "All messages in direct messages";
    pub const DM_MENTIONS: &str = "Mentions and keywords in direct messages";
    pub const GROUP_ALL: &str = "All messages in group rooms";
    pub const GROUP_MENTIONS: &str = "Mentions and keywords in group rooms";
    /// The switch of `@room` mentions.
    pub const ROOM_MENTION: &str = "Notify me for @room";
    /// The field of a new keyword and its button.
    pub const KEYWORD: &str = "New keyword";
    pub const ADD_KEYWORD: &str = "Add keyword";
}

const DM_GROUP: &str = "notify_dm";
const GROUP_GROUP: &str = "notify_group";

/// The whole page, or a line saying the rules are still being read.
pub(super) fn page(ui: &Ui, key: &NotificationsKey) -> AnyView {
    let (ui, key) = (ui.clone(), key.clone());
    boxed(themed(move |t| match &key.rules {
        // The line stands in a card, where the rules will be, not loose on the page. Its
        // title says what is on the way and that it lives on the server, so the desktop
        // switches above it read as ready while these are not.
        None => settings_card(
            t,
            ui.t("notify.loading_title"),
            ui.t("notify.loading_about"),
            super::common::loading_line(t, ui.t("notify.loading")),
        ),
        Some(rules) => boxed(
            Column::new()
                .gap(space::m())
                .align(Align::Stretch)
                .child(default_card(&ui, t, rules, true))
                .child(default_card(&ui, t, rules, false))
                .child(room_mention_card(&ui, t, rules))
                .child(keywords_card(&ui, t, rules)),
        ),
    }))
}

/// The card of one account default: All messages or Mentions and keywords.
fn default_card(ui: &Ui, t: &Theme, rules: &PushRules, dm: bool) -> AnyView {
    let current = if dm {
        rules.dm_default
    } else {
        rules.group_default
    };
    let place = if dm { "dm" } else { "group" };
    let choices = [
        (NotificationMode::AllMessages, "all"),
        (NotificationMode::MentionsAndKeywords, "mentions"),
    ]
    .into_iter()
    .map(|(mode, id)| {
        let pick_ui = ui.clone();
        Choice {
            swatch: None,
            split: false,
            name: ui.t(&format!("notify.{place}.{id}")),
            label: ui.t(&format!("notify.{id}")),
            detail: None,
            on: current == mode,
            pick: Box::new(move || {
                pick_ui.dispatch(Command::SetDefaultNotificationMode { dm, mode });
            }),
        }
    })
    .collect();
    let (title, about, group) = if dm {
        ("notify.dm.title", "notify.dm.about", DM_GROUP)
    } else {
        ("notify.group.title", "notify.group.about", GROUP_GROUP)
    };
    let title = ui.t(title);
    settings_card(
        t,
        title.clone(),
        ui.t(about),
        radio_list_keyed(ui, t, group, &title, true, choices),
    )
}

/// The `@room` card: one switch.
fn room_mention_card(ui: &Ui, t: &Theme, rules: &PushRules) -> AnyView {
    let name = ui.t("notify.room_mention.switch");
    let toggle_ui = ui.clone();
    let switch = AnyViewRef::new(
        ui.kept_ref(names::ROOM_MENTION),
        with_label(
            Switch::new(rules.room_mention)
                .on_toggle(move |v| toggle_ui.dispatch(Command::SetRoomMentionNotify(v))),
            name.clone(),
        ),
    );
    settings_card(
        t,
        ui.t("notify.room_mention.title"),
        ui.t("notify.room_mention.about"),
        boxed(
            Row::new()
                .gap(space::m())
                .align(Align::Center)
                .child(switch)
                .child(Text::new(name).size(text::body()).bold()),
        ),
    )
}

/// The keyword card: a row per keyword with its Remove button, then the field to add one.
fn keywords_card(ui: &Ui, t: &Theme, rules: &PushRules) -> AnyView {
    let mut list = Column::new().gap(space::s()).align(Align::Stretch);
    if rules.keywords.is_empty() {
        list = list.child(muted_wrapped(t, ui.t("notify.keywords.none")));
    }
    for keyword in &rules.keywords {
        let (remove_ui, word) = (ui.clone(), keyword.clone());
        // A bin at the row's end, plain at rest like every icon button. Its tooltip and name
        // say which keyword goes.
        let remove = icon_button(
            t,
            ui.f("notify.keywords.remove", &[("keyword", keyword)]),
            MdIcon::outlined("delete", outlined::ICON_DELETE),
            move || remove_ui.dispatch(Command::RemoveKeyword(word.clone())),
        );
        list = list.child(
            Row::new()
                .gap(space::m())
                .align(Align::Center)
                .child(Text::new(keyword.clone()).size(text::body()))
                .child(remove),
        );
    }
    let draft = ui.inner.forms.borrow().keyword.clone();
    let (input_ui, add_ui) = (ui.clone(), ui.clone());
    let add = Row::new()
        .gap(space::s())
        .align(Align::Center)
        .child(AnyViewRef::new(
            ui.kept_ref(names::KEYWORD),
            field_input(
                ui.t("notify.keywords.field"),
                crate::theme::settings_field(),
                &draft,
                move |v| input_ui.inner.forms.borrow_mut().keyword = v.to_owned(),
            ),
        ))
        .child(AnyViewRef::new(
            ui.kept_ref(names::ADD_KEYWORD),
            button(ui.t("notify.keywords.add"))
                .display(ui.t("notify.keywords.add_short"))
                .on_click(move || {
                    let word = add_ui.inner.forms.borrow().keyword.clone();
                    add_ui.dispatch(Command::AddKeyword(word));
                }),
        ));
    settings_card(
        t,
        ui.t("notify.keywords.title"),
        ui.t("notify.keywords.about"),
        boxed(list.child(add)),
    )
}
