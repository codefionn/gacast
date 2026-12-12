//! The OS notifications card of Settings, Notifications: the switches start on and send their setting.

mod common;

use common::{click, flatten, open_tab, serial, start};
use gacast_core::Command;
use gacast_ui::names::settings;
use gacast_ui::{SettingsTab, fixtures};
use schnellui::a11y::Role;
use schnellui::testing::Simulator;

fn on(sim: &Simulator, name: &str) -> bool {
    flatten(&sim.tree())
        .into_iter()
        .find(|n| n.role == "switch" && n.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("no {name} switch"))
        .state
        .iter()
        .any(|s| s == "checked")
}

#[test]
fn both_switches_start_on_and_send_their_setting() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    open_tab(&ui, &mut sim, SettingsTab::Notifications);
    assert!(on(&sim, settings::NOTIFICATIONS));
    assert!(on(&sim, settings::NOTIFICATION_CONTENT));
    sink.clear();
    click(&ui, &mut sim, Role::Switch, settings::NOTIFICATION_CONTENT);
    assert_eq!(
        sink.commands(),
        vec![Command::SetNotificationContent(false)]
    );
    assert!(!on(&sim, settings::NOTIFICATION_CONTENT));
    sink.clear();
    click(&ui, &mut sim, Role::Switch, settings::NOTIFICATIONS);
    assert_eq!(sink.commands(), vec![Command::SetNotifications(false)]);
    assert!(!on(&sim, settings::NOTIFICATIONS));
    assert!(!ui.with_state(|s| s.notifications.enabled));
}

#[test]
fn call_notifications_start_on_and_stay_live_without_notifications() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    open_tab(&ui, &mut sim, SettingsTab::Notifications);
    assert!(on(&sim, settings::CALL_NOTIFICATIONS));
    // The ring plays without OS notifications, so the switch still works with them off.
    click(&ui, &mut sim, Role::Switch, settings::NOTIFICATIONS);
    sink.clear();
    click(&ui, &mut sim, Role::Switch, settings::CALL_NOTIFICATIONS);
    assert_eq!(sink.commands(), vec![Command::SetCallNotifications(false)]);
    assert!(!on(&sim, settings::CALL_NOTIFICATIONS));
    assert!(!ui.with_state(|s| s.notifications.calls));
}
