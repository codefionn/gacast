//! The log book: what the app writes with `tracing` is kept on this device for a week, so
//! that the user can copy or save the lines around a problem and send them to whoever fixes
//! it. Nothing of it leaves the device by itself: Settings > General copies it or saves it,
//! and only for the time the user picks.
//!
//! There are two logs. The plain one, `log.redb` in the data dir, is written from the first
//! line on, before any account key is read: it has warnings and errors, and what gacast and
//! the call libraries say at info. The sealed one, `log.redb` in the active account's dir,
//! is encrypted with the account key and takes the rest while an account is open: gacast's
//! debug lines and what the libraries say at info. A line goes to one of them, never both.
//! Either way a line is scrubbed of anything that looks like a token first.

use std::{
    cell::Cell,
    path::Path,
    sync::{
        Arc, Mutex,
        mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use gacast_store::{LogDb, LogLine, StoreError};
use tracing::{
    Event, Level, Subscriber,
    field::{Field, Visit},
};
use tracing_subscriber::{
    Layer,
    filter::{Filtered, Targets},
    layer::Context,
};

/// How long a line stays in the book.
const KEEP: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// The most lines the book holds. A week of a talkative day is far below it.
const KEEP_LINES: i64 = 200_000;
/// A line longer than this is cut.
const MAX_LINE: usize = 4_000;
/// Maximum queued log notes waiting to be written (drops excess lines under log storms).
const LOG_QUEUE_CAP: usize = 4_096;
/// Maximum bytes returned by [`LogBook::text`] to avoid OOM on huge exports.
const MAX_EXPORT_BYTES: usize = 16 * 1024 * 1024;
/// How long lines wait for the next write at most.
const WRITE_EVERY: Duration = Duration::from_secs(1);
/// A batch this large is written at once.
const BATCH: usize = 200;
const PRUNE_EVERY: Duration = Duration::from_secs(60 * 60);

thread_local! {
    /// Set on the thread that writes the book: what the database logs while it writes is not
    /// written again.
    static WRITING: Cell<bool> = const { Cell::new(false) };
}

enum Note {
    /// A line, and whether the plain log may hold it.
    Line(LogLine, bool),
    /// Write what waits, then answer.
    Flush(SyncSender<()>),
}

/// The open book. Dropping the last one stops its thread after it wrote what waited.
pub struct LogBook {
    db: Arc<Mutex<LogDb>>,
    /// The log of the open account, while one is open.
    sealed: Arc<Mutex<Option<LogDb>>>,
    notes: SyncSender<Note>,
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// The time of the next line: now, or a millisecond after the line before it. The two logs
/// are merged by time, so no two lines may share one.
fn next_stamp() -> i64 {
    static LAST: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
    let now = now_ms();
    let mut last = LAST.load(std::sync::atomic::Ordering::Relaxed);
    loop {
        let next = now.max(last + 1);
        match LAST.compare_exchange_weak(
            last,
            next,
            std::sync::atomic::Ordering::Relaxed,
            std::sync::atomic::Ordering::Relaxed,
        ) {
            Ok(_) => return next,
            Err(seen) => last = seen,
        }
    }
}

fn db_lock(db: &Mutex<LogDb>) -> std::sync::MutexGuard<'_, LogDb> {
    db.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl LogBook {
    /// Opens `log.redb` in `data_dir` and starts the thread that writes it.
    pub fn open(data_dir: &Path) -> Result<Arc<Self>, StoreError> {
        let db = Arc::new(Mutex::new(LogDb::open(data_dir)?));
        let (notes, waiting) = sync_channel(LOG_QUEUE_CAP);
        let sealed: Arc<Mutex<Option<LogDb>>> = Arc::default();
        let (writer, writer_sealed) = (db.clone(), sealed.clone());
        std::thread::Builder::new()
            .name("gacast-log".into())
            .spawn(move || write_loop(&writer, &writer_sealed, &waiting))?;
        Ok(Arc::new(Self { db, sealed, notes }))
    }

    /// Opens the sealed log of the account in `account_dir`, which takes the lines the plain
    /// log may not hold from now on. The log of another account is closed first.
    pub fn open_account(
        &self,
        account_dir: &Path,
        key: &gacast_store::Key,
    ) -> Result<(), StoreError> {
        self.close_account();
        let db = LogDb::open_sealed(account_dir, key)?;
        *self
            .sealed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(db);
        Ok(())
    }

    /// Closes the sealed log, after what waited for it is written. The lines that only it
    /// may hold are dropped until an account is open again.
    pub fn close_account(&self) {
        self.flush();
        *self
            .sealed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }

    /// The `tracing` layer that fills the book: everything from info, and gacast's own lines
    /// from debug. [`plain`] says which of the two logs a line goes to.
    #[allow(clippy::type_complexity)]
    pub fn layer<S>(&self) -> Filtered<BookLayer, Targets, S>
    where
        S: Subscriber + for<'a> tracing_subscriber::registry::LookupSpan<'a>,
    {
        BookLayer {
            notes: self.notes.clone(),
        }
        .with_filter(
            Targets::new()
                .with_default(Level::INFO)
                .with_target("gacast", Level::DEBUG)
                // Its proxy caching warns on every portal call.
                .with_target("zbus", Level::ERROR),
        )
    }

    /// Waits until every line written so far is in the database.
    pub fn flush(&self) {
        let (done, wait) = sync_channel(1);
        if self.notes.send(Note::Flush(done)).is_ok() {
            let _ = wait.recv_timeout(Duration::from_secs(5));
        }
    }

    /// The lines of the last `minutes` from both logs, oldest first, and the start and the
    /// end of that time and whether the sealed log was read.
    fn read(&self, minutes: u32) -> Result<(Vec<LogLine>, i64, i64, bool), StoreError> {
        self.flush();
        let now = now_ms();
        let since = now - i64::from(minutes) * 60_000;
        let mut lines = db_lock(&self.db).since(since)?;
        let sealed = match self
            .sealed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_mut()
        {
            Some(db) => {
                lines.extend(db.since(since)?);
                // Both are in the order of writing: the sort keeps that within a millisecond.
                lines.sort_by_key(|line| line.at_ms);
                true
            }
            None => false,
        };
        Ok((lines, since, now, sealed))
    }

    /// The lines of the last `minutes` as text, with a head that says what wrote them.
    /// `None` when there is no line in that time.
    pub fn text(&self, minutes: u32) -> Result<Option<String>, StoreError> {
        let (lines, since, now, sealed) = self.read(minutes)?;
        if lines.is_empty() {
            return Ok(None);
        }
        let mut out = head(Some(lines.len()), since, now, sealed);
        out.push('\n');
        for line in &lines {
            let entry = format!(
                "{} {:>5} {}: {}\n",
                stamp(line.at_ms),
                line.level,
                line.target,
                line.text
            );
            if out.len().saturating_add(entry.len()) > MAX_EXPORT_BYTES {
                out.push_str("... [truncated]\n");
                break;
            }
            out.push_str(&entry);
        }
        Ok(Some(out))
    }

    /// The newest `most` lines of the last `minutes`, oldest first, for the log viewer.
    /// `None` when there is no line in that time.
    pub fn entries(
        &self,
        minutes: u32,
        most: usize,
    ) -> Result<Option<gacast_core::LogLines>, StoreError> {
        let (lines, since, now, sealed) = self.read(minutes)?;
        if lines.is_empty() {
            return Ok(None);
        }
        let skip = lines.len().saturating_sub(most);
        Ok(Some(gacast_core::LogLines {
            head: head(None, since, now, sealed),
            cut: skip > 0,
            lines: lines
                .into_iter()
                .skip(skip)
                .map(|line| gacast_core::LogEntry {
                    stamp: stamp(line.at_ms),
                    level: gacast_core::LogLevel::parse(&line.level),
                    target: line.target,
                    text: line.text,
                })
                .collect(),
        }))
    }
}

/// Writes every panic to the book before the default hook prints it, with a backtrace, so
/// a crash shows in Settings > General even when no terminal saw it. The book is written
/// before the process may end: the hook waits for the line to be in the database, except on
/// the book's own thread, which would wait for itself.
pub fn log_panics(book: Option<Arc<LogBook>>) {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let location = info.location().map(ToString::to_string);
        let text = panic_text(thread.name(), info.payload(), location.as_deref());
        let backtrace = std::backtrace::Backtrace::force_capture();
        tracing::error!(target: "gacast::panic", "{text}");
        tracing::error!(target: "gacast::panic", "backtrace: {backtrace}");
        if let Some(book) = &book
            && !WRITING.with(Cell::get)
        {
            book.flush();
        }
        default(info);
    }));
}

/// What a panic says, in one line: the thread, where, and its message.
fn panic_text(
    thread: Option<&str>,
    payload: &(dyn std::any::Any + Send),
    location: Option<&str>,
) -> String {
    let message = payload
        .downcast_ref::<&str>()
        .map(|s| (*s).to_owned())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "(no message)".to_owned());
    let thread = thread.map_or_else(
        || "an unnamed thread".to_owned(),
        |name| format!("thread {name}"),
    );
    match location {
        Some(at) => format!("panic on {thread} at {at}: {message}"),
        None => format!("panic on {thread}: {message}"),
    }
}

/// The first line of a copy of the log: what wrote it, how many lines follow when that is
/// known here, and the time it covers.
fn head(lines: Option<usize>, since: i64, now: i64, sealed: bool) -> String {
    format!(
        "gacast {} os={} arch={} {}from={} to={} sealed={}",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
        lines.map_or_else(String::new, |n| format!("lines={n} ")),
        stamp(since),
        stamp(now),
        if sealed { "yes" } else { "no" },
    )
}

fn write_loop(db: &Mutex<LogDb>, sealed: &Mutex<Option<LogDb>>, waiting: &Receiver<Note>) {
    WRITING.with(|w| w.set(true));
    // The lines for the plain log, and those for the sealed one.
    let mut batch: (Vec<LogLine>, Vec<LogLine>) = (Vec::new(), Vec::new());
    let mut pruned: Option<Instant> = None;
    let write = |batch: &mut (Vec<LogLine>, Vec<LogLine>), pruned: &mut Option<Instant>| {
        let prune = pruned.is_none_or(|at| at.elapsed() >= PRUNE_EVERY);
        let before = now_ms() - i64::try_from(KEEP.as_millis()).unwrap_or(i64::MAX);
        {
            let mut db = db_lock(db);
            if !batch.0.is_empty() {
                // A line that cannot be kept is lost. Nothing can be said about it here.
                let _ = db.append(&batch.0);
                batch.0.clear();
            }
            if prune {
                let _ = db.prune(before, KEEP_LINES);
            }
        }
        // With no account open, what only the sealed log may hold is dropped.
        if let Some(db) = sealed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_mut()
        {
            if !batch.1.is_empty() {
                let _ = db.append(&batch.1);
            }
            if prune {
                let _ = db.prune(before, KEEP_LINES);
            }
        }
        batch.1.clear();
        if prune {
            *pruned = Some(Instant::now());
        }
    };
    loop {
        match waiting.recv_timeout(WRITE_EVERY) {
            Ok(Note::Line(line, plain)) => {
                if plain {
                    batch.0.push(line);
                } else {
                    batch.1.push(line);
                }
                if batch.0.len() + batch.1.len() >= BATCH {
                    write(&mut batch, &mut pruned);
                }
            }
            Ok(Note::Flush(done)) => {
                write(&mut batch, &mut pruned);
                let _ = done.send(());
            }
            Err(RecvTimeoutError::Timeout) => write(&mut batch, &mut pruned),
            Err(RecvTimeoutError::Disconnected) => {
                write(&mut batch, &mut pruned);
                return;
            }
        }
    }
}

/// The layer of [`LogBook::layer`].
pub struct BookLayer {
    notes: SyncSender<Note>,
}

/// Collects the message of an event and its fields behind it, as `key=value`.
#[derive(Default)]
struct Words {
    message: String,
    fields: String,
}

impl Visit for Words {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        use std::fmt::Write as _;
        if field.name() == "message" {
            let _ = write!(self.message, "{value:?}");
        } else {
            let _ = write!(self.fields, " {}={value:?}", field.name());
        }
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "message" {
            self.message.push_str(value);
        } else {
            self.record_debug(field, &value);
        }
    }
}

impl<S: Subscriber> Layer<S> for BookLayer {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let meta = event.metadata();
        let target = meta.target();
        // What the database says while the book is written would be written again.
        if WRITING.with(Cell::get) || target.starts_with("gluesql") || target.starts_with("redb") {
            return;
        }
        let mut words = Words::default();
        event.record(&mut words);
        words.message.push_str(&words.fields);
        let _ = self.notes.try_send(Note::Line(
            LogLine {
                at_ms: next_stamp(),
                level: meta.level().as_str().to_owned(),
                target: target.to_owned(),
                text: scrub(&words.message),
            },
            plain(*meta.level(), target),
        ));
    }
}

/// Whether the plain log may hold a line of `level` from `target`: warnings and errors of
/// everything, and what gacast and the call libraries say at info. The rest says more about
/// what the user does, and goes to the sealed log.
fn plain(level: Level, target: &str) -> bool {
    // Its proxy caching warns on every portal call.
    if target.starts_with("zbus") {
        return level <= Level::ERROR;
    }
    let own = ["gacast", "livekit", "libwebrtc"]
        .iter()
        .any(|prefix| target.starts_with(prefix));
    level <= Level::WARN || (own && level <= Level::INFO)
}

/// Whether `c` can be part of a token: base64, base64url, a JWT's dots.
fn token_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '+' | '/' | '=' | '~')
}

/// What starts a token by itself.
const TOKEN_STARTS: [&str; 5] = ["syt_", "syr_", "mat_", "mct_", "eyJ"];
/// Words whose value is a secret (matched case-insensitively): `access_token=..`,
/// `"password": ".."`, `Bearer ..`, `Basic ..`, `cookie: ..`.
const SECRET_NAMES: [&str; 12] = [
    "access_token",
    "refresh_token",
    "id_token",
    "recovery_key",
    "passphrase",
    "password",
    "bearer",
    "basic",
    "secret",
    "cookie",
    "token",
    "jwt",
];
const REDACTED: &str = "[redacted]";

fn starts_with_ignore_ascii_case(haystack: &str, needle: &str) -> bool {
    haystack
        .as_bytes()
        .get(..needle.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(needle.as_bytes()))
}

/// `line` without what looks like a token, loopback media URL, or password, on one row and no
/// longer than [`MAX_LINE`].
fn scrub(line: &str) -> String {
    let mut out = String::with_capacity(line.len().min(MAX_LINE));
    let mut rest = line;
    'scan: while !rest.is_empty() {
        // Redact loopback media server URLs (`http://127.0.0.1:<port>/<token>`).
        if starts_with_ignore_ascii_case(rest, "http://127.0.0.1:") {
            let after = &rest["http://127.0.0.1:".len()..];
            if let Some(slash) = after.find('/')
                && after[..slash].bytes().all(|b| b.is_ascii_digit())
                && slash > 0
            {
                let end = after[slash..]
                    .find(|c: char| !token_char(c))
                    .map_or(after.len(), |i| slash + i);
                if end > slash + 8 {
                    out.push_str("[local-media]");
                    rest = &after[end..];
                    continue 'scan;
                }
            }
        }
        for start in TOKEN_STARTS {
            // Only at the start of a word, and only when more follows: "eyJ" alone is no token.
            let boundary = out.chars().next_back().is_none_or(|c| !token_char(c));
            if boundary && rest.starts_with(start) {
                let len = rest.find(|c| !token_char(c)).unwrap_or(rest.len());
                if len >= start.len() + 8 {
                    out.push_str(REDACTED);
                    rest = &rest[len..];
                    continue 'scan;
                }
            }
        }
        let word_boundary = out
            .chars()
            .next_back()
            .is_none_or(|c| !(c.is_ascii_alphanumeric() || c == '_'));
        if word_boundary {
            for name in SECRET_NAMES {
                if starts_with_ignore_ascii_case(rest, name) {
                    let after_name = &rest[name.len()..];
                    if after_name
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
                    {
                        continue;
                    }
                    out.push_str(&rest[..name.len()]);
                    rest = after_name;
                    // The separators between the name and its value.
                    let skip = rest
                        .find(|c: char| !matches!(c, '"' | '\'' | '\\' | ':' | '=' | ' '))
                        .unwrap_or(rest.len());
                    let sep = &rest[..skip];
                    let auth_scheme = matches!(name, "bearer" | "basic");
                    // A name with nothing set to it is a word of a sentence.
                    let set = sep.contains([':', '=']) || (auth_scheme && skip > 0);
                    if set {
                        let opening_quote = sep.chars().rev().find(|&c| c == '"' || c == '\'');
                        let quoted = opening_quote.is_some()
                            && sep.ends_with(['"', '\''])
                            && sep.contains([':', '=']);
                        out.push_str(sep);
                        rest = &rest[skip..];
                        if let Some(q) = opening_quote.filter(|_| quoted) {
                            // Redact the full quoted value, including spaces and symbols.
                            let mut end = 0;
                            let mut escaped = false;
                            for (i, ch) in rest.char_indices() {
                                if escaped {
                                    escaped = false;
                                } else if ch == '\\' {
                                    escaped = true;
                                } else if ch == q {
                                    end = i;
                                    break;
                                }
                                end = i + ch.len_utf8();
                            }
                            if end > 0 {
                                out.push_str(REDACTED);
                                rest = &rest[end..];
                            }
                        } else {
                            let len = rest
                                .find(|c: char| {
                                    c.is_whitespace()
                                        || matches!(c, ',' | '&' | '}' | ']' | ';' | '"' | '\'')
                                })
                                .unwrap_or(rest.len());
                            if len > 0 {
                                out.push_str(REDACTED);
                                rest = &rest[len..];
                            }
                        }
                    }
                    continue 'scan;
                }
            }
        }
        let Some(c) = rest.chars().next() else { break };
        match c {
            '\n' => out.push_str("\\n"),
            '\r' => {}
            c => out.push(c),
        }
        rest = &rest[c.len_utf8()..];
        if out.len() >= MAX_LINE {
            out.push('…');
            break;
        }
    }
    out
}

/// `ms` since the epoch as `2026-11-21T21:48:26.951Z`.
fn stamp(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let millis = ms.rem_euclid(1000);
    let days = secs.div_euclid(86_400);
    let of_day = secs.rem_euclid(86_400);
    // Days to a civil date, after Howard Hinnant's algorithm.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{millis:03}Z",
        of_day / 3600,
        of_day % 3600 / 60,
        of_day % 60
    )
}

#[cfg(test)]
mod tests {
    use tracing_subscriber::layer::SubscriberExt as _;

    use super::*;

    #[test]
    fn the_viewer_gets_the_newest_lines_with_their_levels() {
        let dir = tempfile::tempdir().unwrap();
        let book = LogBook::open(dir.path()).unwrap();
        assert_eq!(book.entries(15, 10).unwrap(), None);
        let subscriber = tracing_subscriber::registry().with(book.layer());
        tracing::subscriber::with_default(subscriber, || {
            tracing::error!(target: "gacast_app::calls", "first");
            tracing::warn!(target: "matrix_sdk::sync", "second");
            tracing::info!(target: "gacast_app", "third");
        });
        let all = book.entries(15, 10).unwrap().expect("lines");
        assert!(!all.cut);
        assert!(all.head.starts_with("gacast ") && all.head.ends_with("sealed=no"));
        let levels: Vec<_> = all.lines.iter().map(|l| l.level).collect();
        assert_eq!(
            levels,
            [
                gacast_core::LogLevel::Error,
                gacast_core::LogLevel::Warn,
                gacast_core::LogLevel::Info
            ]
        );
        assert!(
            all.lines[0]
                .line()
                .ends_with("ERROR gacast_app::calls: first")
        );
        // Past the most the viewer takes, the oldest go and the answer says so.
        let newest = book.entries(15, 2).unwrap().expect("lines");
        assert!(newest.cut);
        let texts: Vec<_> = newest.lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, ["second", "third"]);
    }

    #[test]
    fn a_panic_is_one_line_with_where_it_happened() {
        let payload: Box<dyn std::any::Any + Send> = Box::new("index out of bounds");
        assert_eq!(
            panic_text(Some("gacast-log"), payload.as_ref(), Some("src/a.rs:3:9")),
            "panic on thread gacast-log at src/a.rs:3:9: index out of bounds"
        );
        let payload: Box<dyn std::any::Any + Send> = Box::new(String::from("boom"));
        assert_eq!(
            panic_text(None, payload.as_ref(), None),
            "panic on an unnamed thread: boom"
        );
        let payload: Box<dyn std::any::Any + Send> = Box::new(7_u8);
        assert_eq!(
            panic_text(Some("main"), payload.as_ref(), None),
            "panic on thread main: (no message)"
        );
    }

    #[test]
    fn a_stamp_is_the_utc_date_and_time() {
        assert_eq!(stamp(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(stamp(1_795_297_706_951), "2026-11-21T21:48:26.951Z");
        assert_eq!(stamp(951_782_400_000), "2000-02-29T00:00:00.000Z");
    }

    #[test]
    fn tokens_and_passwords_do_not_reach_the_book() {
        assert_eq!(
            scrub("GET /sync?access_token=syt_YWxpY2U_abcdefghij_1a2b3c failed"),
            "GET /sync?access_token=[redacted] failed"
        );
        assert_eq!(
            scrub(r#"body {"password": "hunter2!", "user": "alice"}"#),
            r#"body {"password": "[redacted]", "user": "alice"}"#
        );
        assert_eq!(
            scrub("Authorization: Bearer abc.def.ghi and more"),
            "Authorization: Bearer [redacted] and more"
        );
        assert_eq!(
            scrub("token eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJhIn0.c2ln ok"),
            "token [redacted] ok"
        );
        // Words of a sentence stay.
        assert_eq!(
            scrub("the password was wrong, eyJ is short"),
            "the password was wrong, eyJ is short"
        );
        assert_eq!(scrub("one\ntwo\r"), "one\\ntwo");
        assert!(scrub(&"x ".repeat(5_000)).len() <= MAX_LINE + 4);
    }

    #[test]
    fn the_book_keeps_what_tracing_writes_and_gives_back_the_last_minutes() {
        let dir = tempfile::tempdir().unwrap();
        let book = LogBook::open(dir.path()).unwrap();
        assert_eq!(book.text(15).unwrap(), None);
        let subscriber = tracing_subscriber::registry().with(book.layer());
        tracing::subscriber::with_default(subscriber, || {
            tracing::info!(target: "gacast_app::calls", room = "!r:x", "join failed: {}", 403);
            tracing::debug!(target: "gacast_matrix::rtc", "asked for the call server");
            tracing::info!(target: "matrix_sdk::sync", "chatter of a library");
            tracing::warn!(target: "matrix_sdk::sync", "sync was slow");
            tracing::warn!(target: "zbus::proxy", "proxy caching");
            tracing::info!(target: "gacast_app", "with access_token=syt_abcdefghijklmnop");
        });
        let text = book.text(15).unwrap().expect("lines");
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines[0].starts_with("gacast "), "{text}");
        assert!(
            lines[0].contains("lines=3 ") && lines[0].ends_with("sealed=no"),
            "{text}"
        );
        assert!(
            lines[1].ends_with(" INFO gacast_app::calls: join failed: 403 room=\"!r:x\""),
            "{text}"
        );
        // Without an account, gacast's debug lines and the chatter of libraries are dropped.
        assert!(lines[2].ends_with(" WARN matrix_sdk::sync: sync was slow"));
        assert!(lines[3].ends_with("with access_token=[redacted]"), "{text}");
        assert_eq!(lines.len(), 4);

        // With an account open they go to its sealed log, and the export has both in order.
        let account = tempfile::tempdir().unwrap();
        let key = gacast_store::Key::from_bytes([3; 32]);
        book.open_account(account.path(), &key).unwrap();
        let subscriber = tracing_subscriber::registry().with(book.layer());
        tracing::subscriber::with_default(subscriber, || {
            tracing::debug!(target: "gacast_matrix::rtc", "asked for the call server");
            tracing::info!(target: "gacast_app::calls", "joined");
            tracing::info!(target: "matrix_sdk::sync", "chatter of a library");
            tracing::warn!(target: "zbus::proxy", "proxy caching");
        });
        let text = book.text(15).unwrap().expect("lines");
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines[0].ends_with("sealed=yes"), "{text}");
        assert_eq!(lines.len(), 7, "{text}");
        assert!(lines[4].ends_with("DEBUG gacast_matrix::rtc: asked for the call server"));
        assert!(lines[5].ends_with(" INFO gacast_app::calls: joined"));
        assert!(lines[6].ends_with(" INFO matrix_sdk::sync: chatter of a library"));
        // The plain file has none of what the sealed one took.
        book.close_account();
        let text = book.text(15).unwrap().expect("lines");
        assert_eq!(text.lines().count(), 5, "{text}");
        assert!(!text.contains("chatter") && text.contains("joined"));

        // The book outlives the app.
        drop(book);
        let mut book = LogBook::open(dir.path());
        // The old thread may still hold the file for a moment.
        for _ in 0..50 {
            if book.is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
            book = LogBook::open(dir.path());
        }
        assert!(
            book.unwrap()
                .text(15)
                .unwrap()
                .unwrap()
                .contains("join failed")
        );
    }
}
