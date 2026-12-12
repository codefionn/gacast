//! The Logs card of Settings > General: how far back, and what the last copy or save said;
//! and the log viewer it opens, which shows the lines of that time, narrows them by level and
//! by words, and copies what it shows.

use std::rc::Rc;

use gacast_core::{Command, LogEntry, LogExport, LogLevel, LogLines, Message};

use super::Ui;

/// How far back the log goes that the user copies or saves, in minutes: a quarter of an hour,
/// an hour, a day, and the week the app keeps.
pub(crate) const LOG_SPANS: [u32; 4] = [15, 60, 24 * 60, 7 * 24 * 60];
/// The span a fresh window starts with.
pub(crate) const LOG_SPAN_DEFAULT: u32 = 60;
/// The levels the viewer narrows to, each with those above it. Trace lines are not kept.
pub(crate) const LOG_LEVELS: [LogLevel; 4] = [
    LogLevel::Trace,
    LogLevel::Info,
    LogLevel::Warn,
    LogLevel::Error,
];
/// The most lines the viewer draws: the newest that match. Copy takes every match.
pub(crate) const LOG_ROWS_MOST: usize = 300;

/// What the last copy or save of the log said.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) enum LogNote {
    #[default]
    None,
    /// The app reads the lines.
    Working,
    /// The lines are on the clipboard.
    Copied,
    /// The file that holds them.
    Saved(String),
    Failed(Message),
}

/// The catalog id of the name of a span.
pub(crate) fn log_span_name(minutes: u32) -> &'static str {
    match minutes {
        15 => "settings.logs.span_15m",
        60 => "settings.logs.span_1h",
        1440 => "settings.logs.span_24h",
        _ => "settings.logs.span_7d",
    }
}

/// The catalog id of the name of a level of the viewer's filter.
pub(crate) fn log_level_name(level: LogLevel) -> &'static str {
    match level {
        LogLevel::Error => "logs.level_error",
        LogLevel::Warn => "logs.level_warn",
        LogLevel::Info => "logs.level_info",
        LogLevel::Debug | LogLevel::Trace => "logs.level_all",
    }
}

/// How far the lines of the viewer came.
#[derive(Debug, Clone)]
pub(crate) enum LogLoad {
    Loading,
    Failed(Message),
    Loaded(Rc<LogLines>),
}

/// Which of the viewer's two menus is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LogMenu {
    Span,
    Level,
}

/// The open log viewer.
#[derive(Debug, Clone)]
pub(crate) struct LogView {
    pub minutes: u32,
    pub load: LogLoad,
    /// Grows with every load, so the lines are drawn again when new ones came.
    pub serial: u64,
    /// The least a line must matter to show.
    pub level: LogLevel,
    pub filter: String,
    /// Grows when the filter is emptied by its button, so the field is built again empty.
    pub filter_serial: u64,
    pub menu: Option<LogMenu>,
    /// What the last Copy said.
    pub note: LogNote,
}

/// What the viewer's dialog shows, for the overlay's key: the lines themselves are in
/// [`LogRowsKey`]'s region, so typing in the filter does not build the dialog again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LogViewKey {
    pub minutes: u32,
    pub state: LogViewState,
    pub level: LogLevel,
    pub filter_serial: u64,
    pub menu: Option<LogMenu>,
    pub note: LogNote,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LogViewState {
    Loading,
    Failed(Message),
    Loaded { serial: u64 },
}

/// The lines the viewer draws: which load, and the filter over it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LogRowsKey {
    pub serial: u64,
    pub level: LogLevel,
    pub needle: String,
}

/// Whether `entry` passes a filter of `level` and the words `needle`, already in lower case.
/// The words may be in the module's name or in the line.
pub(crate) fn log_matches(entry: &LogEntry, level: LogLevel, needle: &str) -> bool {
    entry.level <= level
        && (needle.is_empty()
            || entry.target.to_lowercase().contains(needle)
            || entry.text.to_lowercase().contains(needle))
}

impl Ui {
    /// How far back the next copy or save goes, in minutes.
    pub(crate) fn log_span(&self) -> u32 {
        self.inner.log_span.get()
    }

    pub(crate) fn log_note(&self) -> LogNote {
        self.inner.log_note.borrow().clone()
    }

    fn set_log_note(&self, note: LogNote) {
        *self.inner.log_note.borrow_mut() = note;
        self.inner.regions.settings_page.mark_stale();
    }

    /// Picks how far back the log goes. What the last copy said no longer fits.
    pub(crate) fn choose_log_span(&self, minutes: u32) {
        self.inner.log_span.set(minutes);
        self.set_log_note(LogNote::None);
    }

    /// Copy or Save file: the app reads the lines of the chosen time.
    pub(crate) fn export_logs(&self, to_file: bool) {
        self.set_log_note(LogNote::Working);
        self.dispatch(Command::ExportLogs {
            minutes: self.log_span(),
            to_file,
        });
    }

    /// The app's answer: the text goes on the clipboard, the path is shown.
    pub(super) fn logs_exported(&self, result: Result<LogExport, Message>) {
        let note = match result {
            Ok(LogExport::Text(text)) => match self.inner.clipboard.borrow().write_text(&text) {
                Ok(()) => LogNote::Copied,
                Err(e) => LogNote::Failed(Message::with_error("copy.failed", e)),
            },
            Ok(LogExport::File(path)) => LogNote::Saved(path),
            Err(message) => LogNote::Failed(message),
        };
        self.set_log_note(note);
    }

    // --- the log viewer ---

    /// Show logs: opens the viewer on the span of the card, every level and no words, and asks
    /// the app for the lines.
    pub fn open_log_viewer(&self) {
        let minutes = self.log_span();
        *self.inner.log_view.borrow_mut() = Some(LogView {
            minutes,
            load: LogLoad::Loading,
            serial: 0,
            level: LogLevel::Trace,
            filter: String::new(),
            filter_serial: 0,
            menu: None,
            note: LogNote::None,
        });
        self.dispatch(Command::LoadLogs { minutes });
    }

    /// Closes the viewer. Lines still on their way are dropped when they come.
    pub fn close_log_viewer(&self) {
        *self.inner.log_view.borrow_mut() = None;
    }

    fn edit_log_view(&self, f: impl FnOnce(&mut LogView)) {
        if let Some(view) = self.inner.log_view.borrow_mut().as_mut() {
            f(view);
        }
    }

    /// Reads the lines of the viewer's span again, or of `minutes` when another span is
    /// picked. The filter stays.
    pub fn reload_logs(&self, minutes: Option<u32>) {
        let mut asked = None;
        self.edit_log_view(|v| {
            if let Some(minutes) = minutes {
                v.minutes = minutes;
            }
            v.load = LogLoad::Loading;
            v.menu = None;
            v.note = LogNote::None;
            asked = Some(v.minutes);
        });
        if let Some(minutes) = asked {
            self.dispatch(Command::LoadLogs { minutes });
        }
    }

    /// The app's answer to [`Command::LoadLogs`]. Nothing happens when the viewer was closed.
    pub(super) fn logs_loaded(&self, result: Result<LogLines, Message>) {
        self.edit_log_view(|v| {
            v.serial += 1;
            v.load = match result {
                Ok(lines) => LogLoad::Loaded(Rc::new(lines)),
                Err(why) => LogLoad::Failed(why),
            };
        });
    }

    /// Opens or closes one of the viewer's menus.
    pub(crate) fn toggle_log_menu(&self, menu: LogMenu) {
        self.edit_log_view(|v| {
            v.menu = if v.menu == Some(menu) {
                None
            } else {
                Some(menu)
            };
        });
    }

    /// Shows the lines of `level` and those that matter more.
    pub fn set_log_level(&self, level: LogLevel) {
        self.edit_log_view(|v| {
            v.level = level;
            v.menu = None;
            v.note = LogNote::None;
        });
    }

    /// What the viewer's filter holds.
    #[must_use]
    pub fn log_filter(&self) -> String {
        self.inner
            .log_view
            .borrow()
            .as_ref()
            .map(|v| v.filter.clone())
            .unwrap_or_default()
    }

    /// Shows only the lines that hold `text` in their module or their words, whatever the
    /// case. The field keeps the caret: only the lines are drawn again.
    pub fn set_log_filter(&self, text: &str) {
        self.edit_log_view(|v| {
            text.clone_into(&mut v.filter);
        });
        // What Copy said was about other lines. It is in the dialog, which the filter does
        // not build again, so it goes only when something else does.
    }

    /// Empties the filter and its field.
    pub fn clear_log_filter(&self) {
        self.edit_log_view(|v| {
            v.filter.clear();
            v.filter_serial += 1;
            v.note = LogNote::None;
        });
    }

    /// The lines the filter leaves, oldest first, and how many lines were loaded.
    pub(crate) fn log_matches(&self) -> (Vec<LogEntry>, usize) {
        let view = self.inner.log_view.borrow();
        let Some(view) = view.as_ref() else {
            return (Vec::new(), 0);
        };
        let LogLoad::Loaded(lines) = &view.load else {
            return (Vec::new(), 0);
        };
        let needle = view.filter.trim().to_lowercase();
        let shown = lines
            .lines
            .iter()
            .filter(|e| log_matches(e, view.level, &needle))
            .cloned()
            .collect();
        (shown, lines.lines.len())
    }

    /// Whether the app left out the oldest lines of the span.
    pub(crate) fn log_cut(&self) -> bool {
        self.inner
            .log_view
            .borrow()
            .as_ref()
            .is_some_and(|v| matches!(&v.load, LogLoad::Loaded(lines) if lines.cut))
    }

    /// Copy: puts every line the filter leaves on the clipboard, under a head that says what
    /// wrote them and how they were narrowed.
    pub fn copy_log_lines(&self) {
        let Some((head, level, filter)) =
            self.inner
                .log_view
                .borrow()
                .as_ref()
                .and_then(|v| match &v.load {
                    LogLoad::Loaded(lines) => Some((lines.head.clone(), v.level, v.filter.clone())),
                    _ => None,
                })
        else {
            return;
        };
        let (shown, _) = self.log_matches();
        let mut text = format!("{head} lines={} level={}", shown.len(), level.as_str());
        if !filter.trim().is_empty() {
            text.push_str(&format!(" filter={:?}", filter.trim()));
        }
        text.push('\n');
        for entry in &shown {
            text.push_str(&entry.line());
            text.push('\n');
        }
        let note = match self.inner.clipboard.borrow().write_text(&text) {
            Ok(()) => LogNote::Copied,
            Err(e) => LogNote::Failed(Message::with_error("copy.failed", e)),
        };
        self.edit_log_view(|v| v.note = note);
    }

    /// The viewer that shows, for the overlay.
    pub(crate) fn log_view_key(&self) -> Option<LogViewKey> {
        let view = self.inner.log_view.borrow();
        let view = view.as_ref()?;
        Some(LogViewKey {
            minutes: view.minutes,
            state: match &view.load {
                LogLoad::Loading => LogViewState::Loading,
                LogLoad::Failed(why) => LogViewState::Failed(why.clone()),
                LogLoad::Loaded(_) => LogViewState::Loaded {
                    serial: view.serial,
                },
            },
            level: view.level,
            filter_serial: view.filter_serial,
            menu: view.menu,
            note: view.note.clone(),
        })
    }

    /// The lines the viewer draws under its filter.
    pub(crate) fn log_rows_key(&self) -> LogRowsKey {
        let view = self.inner.log_view.borrow();
        view.as_ref().map_or(
            LogRowsKey {
                serial: 0,
                level: LogLevel::Trace,
                needle: String::new(),
            },
            |v| LogRowsKey {
                serial: v.serial,
                level: v.level,
                needle: v.filter.trim().to_lowercase(),
            },
        )
    }
}
