//! The Logs tab of Settings: pick how far back, then copy or save.

mod common;

use common::{click, mentions, open_tab, sent, serial, settle, start, type_into};
use gacast_core::{Command, Event, LogEntry, LogExport, LogLevel, LogLines, Message};
use gacast_ui::{MemoryClipboard, SettingsTab, fixtures};
use schnellui::a11y::Role;

#[test]
fn the_log_of_the_chosen_time_is_copied_or_saved() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    let clipboard = MemoryClipboard::new();
    ui.set_clipboard(clipboard.clone());
    open_tab(&ui, &mut sim, SettingsTab::Logs);

    // An hour unless the user says otherwise.
    assert!(sim.has_state(Role::Radio, Some("Last hour"), "checked"));
    click(&ui, &mut sim, Role::Radio, "Last 24 hours");
    assert!(sim.has_state(Role::Radio, Some("Last 24 hours"), "checked"));

    click(&ui, &mut sim, Role::Button, "Copy logs");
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

    click(&ui, &mut sim, Role::Button, "Save logs to a file");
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

fn entry(level: LogLevel, target: &str, text: &str) -> LogEntry {
    LogEntry {
        stamp: "2026-12-11T20:14:05.120Z".to_owned(),
        level,
        target: target.to_owned(),
        text: text.to_owned(),
    }
}

#[test]
fn the_viewer_shows_filters_and_copies_the_lines_of_the_chosen_time() {
    let _guard = serial();
    let (ui, mut sim, sink) = start(fixtures::signed_in_with_spaces());
    let clipboard = MemoryClipboard::new();
    ui.set_clipboard(clipboard.clone());
    open_tab(&ui, &mut sim, SettingsTab::Logs);
    click(&ui, &mut sim, Role::Radio, "Last 15 minutes");

    click(&ui, &mut sim, Role::Button, "Show logs");
    assert_eq!(sent(&sink).last(), Some(&Command::LoadLogs { minutes: 15 }));
    assert!(mentions(&sim, "Reading the log"));
    ui.apply_event(Event::LogsLoaded(Ok(LogLines {
        head: "gacast 0.1.0 sealed=no".to_owned(),
        cut: false,
        lines: vec![
            entry(LogLevel::Info, "gacast_app::calls", "joining the call"),
            entry(
                LogLevel::Warn,
                "gacast_rtc::session",
                "E2EE state: MissingKey",
            ),
            entry(
                LogLevel::Error,
                "matrix_sdk::http_client",
                "403 delayed events",
            ),
            entry(
                LogLevel::Debug,
                "gacast_matrix::rtc",
                "asked for the call server",
            ),
        ],
    })));
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "4 of 4 lines."));
    assert!(mentions(&sim, "asked for the call server"));

    // Warnings and errors, then only those that name the call module or say "call".
    ui.set_log_level(LogLevel::Warn);
    settle(&ui, &mut sim);
    assert!(mentions(&sim, "2 of 4 lines."));
    assert!(!mentions(&sim, "joining the call"));
    type_into(&ui, &mut sim, "Filter by words or module", "RTC");
    assert!(mentions(&sim, "1 of 4 lines."));
    assert!(mentions(&sim, "MissingKey"));

    click(&ui, &mut sim, Role::Button, "Copy shown lines");
    let copied = clipboard.text().expect("the lines are on the clipboard");
    let lines: Vec<&str> = copied.lines().collect();
    assert_eq!(
        lines,
        [
            "gacast 0.1.0 sealed=no lines=1 level=WARN filter=\"RTC\"",
            "2026-12-11T20:14:05.120Z  WARN gacast_rtc::session: E2EE state: MissingKey",
        ]
    );
    assert!(mentions(&sim, "Copied."));

    // A filter that leaves nothing says so, and Clear filter brings the lines back.
    type_into(
        &ui,
        &mut sim,
        "Filter by words or module",
        "nothing like this",
    );
    assert!(mentions(&sim, "No line matches."));
    click(&ui, &mut sim, Role::Button, "Clear filter");
    assert!(mentions(&sim, "2 of 4 lines."));

    // Lines that come after Close are dropped.
    click(&ui, &mut sim, Role::Button, "Close");
    assert!(!mentions(&sim, "Copy shown lines"));
    ui.apply_event(Event::LogsLoaded(Err(Message::new("logs.empty"))));
    settle(&ui, &mut sim);
    assert!(!mentions(&sim, "Nothing was logged"));
}
