//! The Logs card of Settings > General: how far back, and what the last copy or save said.

use gacast_core::{Command, LogExport, Message};

use super::Ui;

/// How far back the log goes that the user copies or saves, in minutes: a quarter of an hour,
/// an hour, a day, and the week the app keeps.
pub(crate) const LOG_SPANS: [u32; 4] = [15, 60, 24 * 60, 7 * 24 * 60];
/// The span a fresh window starts with.
pub(crate) const LOG_SPAN_DEFAULT: u32 = 60;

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
}
