//! The Logs card of Settings > General: pick how far back, then copy or save.

mod common;

use common::{click, mentions, open_tab, sent, serial, settle, start};
use gacast_core::{Command, Event, LogExport, Message};
use gacast_ui::{MemoryClipboard, SettingsTab, fixtures};
use schnellui::a11y::Role;

#[test]
fn the_log_of_the_chosen_time_is_copied_or_saved() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    let clipboard = MemoryClipboard::new();
    ui.set_clipboard(clipboard.clone());
    open_tab(&ui, &mut sim, SettingsTab::General);

    // An hour unless the user says otherwise.
    assert!(sim.has_state(Role::Radio, Some("Last hour"), "checked"));
    click(&ui, &mut sim, Role::Radio, "Last 24 hours");
    assert!(sim.has_state(Role::Radio, Some("Last 24 hours"), "checked"));

    click(&ui, &mut sim, Role::Button, "Copy to clipboard");
    assert_eq!(
        sent(&sink).last(),
        Some(&Command::ExportLogs {
            minutes: 24 * 60,
            to_file: false
        })
    );
    // Nothing is on the clipboard until the app has read the lines.
    assert_eq!(clipboard.text(), None);
    ui.apply_event(Event::LogsExported(Ok(LogExport::Text(
        "gacast 0.1.0\nINFO join failed".to_owned(),
    ))));
    settle(&ui, &mut sim);
    assert_eq!(
        clipboard.text().as_deref(),
        Some("gacast 0.1.0\nINFO join failed")
    );
    assert!(mentions(&sim, "Copied."));

    click(&ui, &mut sim, Role::Button, "Save to file");
    assert_eq!(
        sent(&sink).last(),
        Some(&Command::ExportLogs {
            minutes: 24 * 60,
            to_file: true
        })
    );
    assert!(!mentions(&sim, "Copied."));
    ui.apply_event(Event::LogsExported(Ok(LogExport::File(
        "/home/alice/Downloads/gacast-log-7.txt".to_owned(),
    ))));
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "/home/alice/Downloads/gacast-log-7.txt"));

    // An empty time says so, and so does a clipboard that refuses.
    ui.apply_event(Event::LogsExported(Err(Message::new("logs.empty"))));
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "Nothing was logged in that time."));
    clipboard.fail_with("no display");
    ui.apply_event(Event::LogsExported(Ok(LogExport::Text("x".to_owned()))));
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "Could not copy: no display"));
}
