//! Push rules in the UI: the row menu's notification entries and the muted mark, and
//! Settings, Notifications with its defaults, the @room switch and the keyword list.

mod common;

use common::{click, flatten, open_tab, serial, settle, start, type_into};
use gacast_core::{Command, Event, NotificationMode, PushRules};
use gacast_ui::names::{notifications, rooms};
use gacast_ui::{SettingsTab, fixtures};
use schnellui::a11y::Role;
use schnellui::accesskit_action::Action;

#[test]
fn the_row_menu_mutes_a_room_and_the_row_says_so() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    click(&ui, &mut sim, Role::Button, "Rust Lang");
    sink.clear();
    sim.action(Action::ShowContextMenu, Role::Button, Some("general"), None)
        .unwrap();
    settle(&ui, &mut sim);
    click(&ui, &mut sim, Role::MenuItem, rooms::MUTE);
    assert_eq!(
        sink.commands(),
        vec![Command::SetRoomNotificationMode {
            room: fixtures::room_id("general"),
            mode: Some(NotificationMode::Mute),
        }]
    );
    // The row changes only once the server's rules say so.
    let muted_row = |sim: &schnellui::testing::Simulator| {
        flatten(&sim.tree()).into_iter().any(|n| {
            n.name.as_deref() == Some("general")
                && n.value
                    .as_deref()
                    .is_some_and(|v| v.starts_with(rooms::MUTED))
        })
    };
    assert!(!muted_row(&sim));
    ui.apply_event(Event::RoomNotificationModeChanged {
        room: fixtures::room_id("general"),
        mode: Some(NotificationMode::Mute),
    });
    settle(&ui, &mut sim);
    assert!(muted_row(&sim));

    // Back to the default.
    sink.clear();
    sim.action(Action::ShowContextMenu, Role::Button, Some("general"), None)
        .unwrap();
    settle(&ui, &mut sim);
    click(&ui, &mut sim, Role::MenuItem, rooms::NOTIFY_DEFAULT);
    assert_eq!(
        sink.commands(),
        vec![Command::SetRoomNotificationMode {
            room: fixtures::room_id("general"),
            mode: None,
        }]
    );
}

#[test]
fn the_notifications_page_sends_each_setting() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    open_tab(&ui, &mut sim, SettingsTab::Notifications);
    ui.apply_event(Event::PushRulesChanged(PushRules {
        keywords: vec!["release".into()],
        ..PushRules::default()
    }));
    settle(&ui, &mut sim);
    sink.clear();

    // The group default is on mentions; All messages in group rooms changes it.
    click(&ui, &mut sim, Role::Radio, notifications::GROUP_ALL);
    click(&ui, &mut sim, Role::Switch, notifications::ROOM_MENTION);
    type_into(&ui, &mut sim, notifications::KEYWORD, " deploy ");
    click(&ui, &mut sim, Role::Button, notifications::ADD_KEYWORD);
    click(&ui, &mut sim, Role::Button, "Remove keyword release");
    assert_eq!(
        sink.commands(),
        vec![
            Command::SetDefaultNotificationMode {
                dm: false,
                mode: NotificationMode::AllMessages,
            },
            Command::SetRoomMentionNotify(false),
            Command::AddKeyword("deploy".into()),
            Command::RemoveKeyword("release".into()),
        ]
    );
}
