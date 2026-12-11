//! Opt-in latency log: bounded CSV rows for app and host phases.
//!
//! The log is off unless `KERN_LATENCY_LOG` names a file. It is the only
//! timing instrument the Windows host has, so its format is deliberately
//! boring and stable:
//!
//! ```text
//! # kern-latency v1
//! monotonic_us,event,phase,dur_us
//! # nested: event rows include phase rows; do not sum rows
//! 1532,key,event,87
//! 1601,key,edit,54
//! ```
//!
//! - `monotonic_us` is the **end** of the section in microseconds (a section's
//!   start is `monotonic_us - dur_us`). The epoch is the log's creation, but a
//!   log opened over a non-empty file continues from the last timestamp
//!   already in it, so a file appended to by sequential launches is
//!   non-decreasing.
//! - `event` is a fixed word from the caller's static vocabulary
//!   ([`Event::name`](crate::Event) for app events, `open_file`, `save`,
//!   `find_query`, `paint_plan`, ... elsewhere).
//! - `phase` is a [`Phase`] name.
//! - `dur_us` is the measured duration in whole microseconds.
//!
//! # Rows nest
//!
//! Rows are inclusive: an `event` row encloses every phase row recorded while
//! that event is handled, and a `find` row can enclose an `edit` row. Do not
//! sum rows across phases - the tree root is the event row. The in-band
//! [`LATENCY_NESTING_NOTE`] line says so in every fresh file.
//!
//! # Privacy
//!
//! Fields are static-only by construction: `event` is `&'static str` and
//! `phase` is an enum, so no document text, query, path or window title can
//! reach the file. Separators inside an event name are replaced with `_` so a
//! row is always four comma-separated fields.
//!
//! # Bounded size, no rotation
//!
//! The log is append-only and capped ([`DEFAULT_SIZE_CAP`]). At the cap it
//! writes one `# capped` marker and stops: it never renames or truncates the
//! live file, because another instance may hold it open - rotation under a
//! second writer loses rows. Rename or truncate the file to start a fresh log.
//! Several instances may append to one file without losing each other's rows
//! (each row is one append), but their timestamps interleave and a fresh file
//! can get the header twice - keep one logging instance at a time for ordered
//! timestamps. Rows are OS-buffered, not fsynced: a power loss can lose or
//! tear the tail, and a torn tail is repaired on the next open.
//!
//! # Failure policy
//!
//! A diagnostic log never breaks the app: [`record`](LatencyLog::record)
//! swallows write errors and reports them as `false` (the first error stops
//! the log for the session), and [`setup`] returns `None` plus a message for
//! an unset, empty or unopenable path.

use std::cell::{Cell, RefCell};
use std::ffi::OsStr;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Environment variable naming the latency log file.
pub const LATENCY_LOG_ENV: &str = "KERN_LATENCY_LOG";

/// Version header of the latency log (one line, then the column header).
pub const LATENCY_HEADER: &str = "# kern-latency v1";

/// Column names, written once after [`LATENCY_HEADER`].
pub const LATENCY_COLUMNS: &str = "monotonic_us,event,phase,dur_us";

/// In-band marker: rows nest and are inclusive.
pub const LATENCY_NESTING_NOTE: &str = "# nested: event rows include phase rows; do not sum rows";

/// Marker written once when the log reaches its cap.
pub const LATENCY_CAP_MARKER: &str = "# capped";

/// Default size cap of the log file.
pub const DEFAULT_SIZE_CAP: u64 = 8 * 1024 * 1024;

/// The measured phase of a row.
///
/// A closed enum, not a string: a call site cannot log free text in this
/// column even by accident. Phases are the explicitly broken-out regions, not
/// an exhaustive partition of an event - everything is inside the event row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Phase {
    /// Whole-event handling (the app's `handle`), inclusive of every other
    /// row of that event.
    Event,
    /// Opening a document: file read, decode, install, first layout.
    Open,
    /// Applying one editor command.
    Edit,
    /// Explicit layout sync (width, viewport, metrics, inset).
    Layout,
    /// Find-bar work (query matching, navigation, replace).
    Find,
    /// Building the paint plan (decoration pieces and text runs).
    Decoration,
    /// Preparing a save (encode and the pending write).
    Save,
}

impl Phase {
    /// Every phase, in the order a session usually produces them.
    pub const ALL: [Phase; 7] = [
        Phase::Event,
        Phase::Open,
        Phase::Edit,
        Phase::Layout,
        Phase::Find,
        Phase::Decoration,
        Phase::Save,
    ];

    /// The column name of this phase.
    pub fn name(self) -> &'static str {
        match self {
            Phase::Event => "event",
            Phase::Open => "open",
            Phase::Edit => "edit",
            Phase::Layout => "layout",
            Phase::Find => "find",
            Phase::Decoration => "decoration",
            Phase::Save => "save",
        }
    }
}

/// What asking for the log produced: the log (if it opened) and why not.
#[derive(Debug, Default)]
pub struct LatencySetup {
    /// The log, when the path opened.
    pub log: Option<LatencyLog>,
    /// Why no log was opened, when the environment asked for one.
    pub error: Option<String>,
}

/// The opt-in latency log: one bounded, append-only CSV file.
///
/// Cheap to keep as `Option<LatencyLog>`: the disabled path is a `None`
/// check. `record` takes `&self` (the file writes through `&File`) so even
/// read-only paint paths can be timed; the size counter is interior-mutable
/// for that reason.
#[derive(Debug)]
pub struct LatencyLog {
    path: PathBuf,
    file: RefCell<File>,
    start: Instant,
    offset_us: u64,
    bytes: Cell<u64>,
    cap: u64,
    stopped: Cell<bool>,
}

impl LatencyLog {
    /// The log named by `KERN_LATENCY_LOG`, or `None`.
    ///
    /// Unset, empty, or a path that cannot be opened is no log: a diagnostic
    /// must never make the app fail to start. Use [`setup_from_env`] to learn
    /// why no log was opened.
    pub fn from_env() -> Option<Self> {
        setup_from_env().log
    }

    /// Create or append to the log at `path` with the default size cap.
    ///
    /// An empty file gets the header block; an existing one is appended to
    /// (the log assumes it owns the file). A file not ending in a newline
    /// (a torn row from a crash) gets one first, so the next row is not glued
    /// to the fragment.
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        Self::open_with_cap(path, DEFAULT_SIZE_CAP)
    }

    /// [`open`](Self::open) with an explicit size cap (small in tests).
    pub fn open_with_cap(path: impl AsRef<Path>, cap: u64) -> io::Result<Self> {
        let path = path.as_ref().to_path_buf();
        let mut file = OpenOptions::new()
            .create(true)
            .read(true)
            .append(true)
            .open(&path)?;
        let len = file.metadata()?.len();
        if len == 0 {
            file.write_all(header_text().as_bytes())?;
        } else if !ends_with_newline(&mut file)? {
            file.write_all(b"\n")?;
        }
        let len = file.metadata()?.len();
        let offset_us = last_timestamp_us(&mut file)?.unwrap_or(0);
        Ok(Self {
            path,
            file: RefCell::new(file),
            start: Instant::now(),
            offset_us,
            bytes: Cell::new(len),
            cap: cap.max(minimum_cap()),
            stopped: Cell::new(len >= cap.max(minimum_cap())),
        })
    }

    /// Where the log is written.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The size cap in bytes.
    pub fn cap(&self) -> u64 {
        self.cap
    }

    /// Whether the log has stopped (cap reached or a write failed).
    pub fn is_stopped(&self) -> bool {
        self.stopped.get()
    }

    /// Record one row: `monotonic_us,event,phase,dur_us`.
    ///
    /// Returns whether the row was written. I/O errors and a reached cap are
    /// swallowed (the log stops instead of retrying forever), so a diagnostic
    /// can never break the app.
    pub fn record(&self, event: &'static str, phase: Phase, duration: Duration) -> bool {
        if self.stopped.get() {
            return false;
        }
        let timestamp_us = self
            .offset_us
            .saturating_add(u64::try_from(self.start.elapsed().as_micros()).unwrap_or(u64::MAX));
        let duration_us = u64::try_from(duration.as_micros()).unwrap_or(u64::MAX);
        let mut line = String::with_capacity(48);
        use std::fmt::Write as _;
        let _ = write!(line, "{timestamp_us},");
        for ch in event.chars() {
            line.push(match ch {
                ',' | '\n' | '\r' => '_',
                other => other,
            });
        }
        let _ = writeln!(line, ",{},{duration_us}", phase.name());

        // Reserve room for the cap marker so it always fits when the cap is
        // reached (the file stays strictly bounded).
        let limit = self.cap.saturating_sub(LATENCY_CAP_MARKER.len() as u64 + 1);
        if self.bytes.get().saturating_add(line.len() as u64) > limit {
            self.cap_out();
            return false;
        }
        let mut file = self.file.borrow_mut();
        if file.write_all(line.as_bytes()).is_err() {
            // A broken handle would fail every later row: stop after the first.
            self.stopped.set(true);
            return false;
        }
        self.bytes.set(self.bytes.get() + line.len() as u64);
        true
    }

    /// Write the cap marker (if it fits) and stop.
    fn cap_out(&self) {
        let marker = format!("{LATENCY_CAP_MARKER}\n");
        let mut file = self.file.borrow_mut();
        if self.bytes.get() + marker.len() as u64 <= self.cap
            && file.write_all(marker.as_bytes()).is_ok()
        {
            self.bytes.set(self.bytes.get() + marker.len() as u64);
        }
        self.stopped.set(true);
    }
}

/// Ask the environment for a log, keeping the reason it could not open.
pub fn setup_from_env() -> LatencySetup {
    setup(std::env::var_os(LATENCY_LOG_ENV).as_deref())
}

/// Ask for a log at `value` (the raw environment value), keeping the reason
/// it could not open.
///
/// The pure, testable half of [`setup_from_env`]: no environment mutation.
pub fn setup(value: Option<&OsStr>) -> LatencySetup {
    let Some(path) = env_path(value) else {
        return LatencySetup::default();
    };
    match LatencyLog::open(&path) {
        Ok(log) => LatencySetup {
            log: Some(log),
            error: None,
        },
        Err(err) => LatencySetup {
            log: None,
            error: Some(format!(
                "KERN_LATENCY_LOG={} could not be opened: {err}",
                path.display()
            )),
        },
    }
}

/// The header block every fresh log starts with.
fn header_text() -> String {
    format!("{LATENCY_HEADER}\n{LATENCY_COLUMNS}\n{LATENCY_NESTING_NOTE}\n")
}

/// Length of [`header_text`].
fn header_len() -> u64 {
    (LATENCY_HEADER.len() + LATENCY_COLUMNS.len() + LATENCY_NESTING_NOTE.len() + 3) as u64
}

/// The smallest cap: enough for the header block and nothing else.
fn minimum_cap() -> u64 {
    header_len()
}

/// Whether `file` ends with a newline (empty files count as ending cleanly).
fn ends_with_newline(file: &mut File) -> io::Result<bool> {
    let len = file.metadata()?.len();
    if len == 0 {
        return Ok(true);
    }
    file.seek(SeekFrom::End(-1))?;
    let mut byte = [0u8; 1];
    file.read_exact(&mut byte)?;
    Ok(byte[0] == b'\n')
}

/// The timestamp of the last data row in `file`, if any.
///
/// Reads only the tail: a row is far smaller than the window. Comment lines
/// (the header, the nesting note, the cap marker) and the column line are
/// skipped; a torn or foreign line is ignored and the search continues
/// backwards.
fn last_timestamp_us(file: &mut File) -> io::Result<Option<u64>> {
    const WINDOW: u64 = 8 * 1024;
    let len = file.metadata()?.len();
    let window = len.min(WINDOW);
    file.seek(SeekFrom::Start(len - window))?;
    let mut tail = Vec::with_capacity(window as usize);
    let mut reader = io::Read::by_ref(&mut *file).take(window);
    reader.read_to_end(&mut tail)?;
    let text = String::from_utf8_lossy(&tail);
    for line in text.lines().rev() {
        let line = line.trim_end();
        if line.is_empty() || line.starts_with('#') || line == LATENCY_COLUMNS {
            continue;
        }
        if let Ok(value) = line.split(',').next().unwrap_or_default().parse::<u64>() {
            return Ok(Some(value));
        }
    }
    Ok(None)
}

/// Resolve the log path from an environment value.
///
/// Unset and empty are no log. A non-Unicode value is still a valid path on
/// the platforms this app runs on (`PathBuf` accepts it), so it is kept.
fn env_path(value: Option<&OsStr>) -> Option<PathBuf> {
    let value = value?;
    if value.is_empty() {
        return None;
    }
    Some(PathBuf::from(value))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::var_os("CARGO_TARGET_TMPDIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("target")
                    .join("tmp")
            });
        std::fs::create_dir_all(&dir).expect("create scratch dir");
        dir.join(name)
    }

    fn read(path: &Path) -> String {
        std::fs::read_to_string(path).unwrap_or_default()
    }

    /// Data rows: not comments, not the column line.
    fn rows(text: &str) -> Vec<Vec<String>> {
        text.lines()
            .filter(|line| !line.starts_with('#') && *line != LATENCY_COLUMNS)
            .map(|line| line.split(',').map(str::to_string).collect())
            .collect()
    }

    #[test]
    fn every_phase_has_a_distinct_name() {
        let mut names: Vec<&str> = Phase::ALL.iter().map(|phase| phase.name()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), Phase::ALL.len());
        for phase in Phase::ALL {
            assert!(phase.name().chars().all(|ch| ch.is_ascii_lowercase()));
        }
    }

    #[test]
    fn open_writes_the_header_columns_and_nesting_note() {
        let path = scratch("latency-open.csv");
        let _ = std::fs::remove_file(&path);
        let log = LatencyLog::open(&path).expect("open");
        assert_eq!(log.path(), path);
        assert_eq!(log.cap(), DEFAULT_SIZE_CAP);
        assert!(!log.is_stopped());
        let text = read(&path);
        assert_eq!(
            text,
            format!("{LATENCY_HEADER}\n{LATENCY_COLUMNS}\n{LATENCY_NESTING_NOTE}\n")
        );
    }

    #[test]
    fn reopen_appends_without_a_second_header_and_continues_the_timeline() {
        let path = scratch("latency-reopen.csv");
        let _ = std::fs::remove_file(&path);
        let first = LatencyLog::open(&path).expect("open");
        assert!(first.record("key", Phase::Event, Duration::from_micros(7)));
        drop(first);
        let second = LatencyLog::open(&path).expect("reopen");
        assert!(second.record("save", Phase::Save, Duration::from_micros(9)));
        let text = read(&path);
        assert_eq!(text.matches(LATENCY_HEADER).count(), 1);
        assert_eq!(text.matches(LATENCY_COLUMNS).count(), 1);
        let rows = rows(&text);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0][1], "key");
        assert_eq!(rows[0][2], "event");
        assert_eq!(rows[1][1], "save");
        assert_eq!(rows[1][2], "save");
        let first_us: u64 = rows[0][0].parse().expect("timestamp");
        let second_us: u64 = rows[1][0].parse().expect("timestamp");
        assert!(
            second_us >= first_us,
            "the second launch continues after the first: {first_us} -> {second_us}"
        );
    }

    #[test]
    fn the_timeline_continues_from_the_last_row_of_an_existing_file() {
        let path = scratch("latency-seed.csv");
        std::fs::write(
            &path,
            format!("{LATENCY_HEADER}\n{LATENCY_COLUMNS}\n1000000,old,event,5\n"),
        )
        .expect("seed file");
        let log = LatencyLog::open(&path).expect("open");
        assert!(log.record("new", Phase::Event, Duration::from_micros(1)));
        let text = read(&path);
        let last = rows(&text).pop().expect("a new row");
        let timestamp: u64 = last[0].parse().expect("timestamp");
        assert!(
            timestamp >= 1_000_000,
            "the epoch continues from the last timestamp, got {timestamp}"
        );
    }

    #[test]
    fn rows_are_exactly_four_fields_with_monotonic_timestamps() {
        let path = scratch("latency-format.csv");
        let _ = std::fs::remove_file(&path);
        let log = LatencyLog::open(&path).expect("open");
        for (index, phase) in Phase::ALL.into_iter().enumerate() {
            assert!(log.record("probe", phase, Duration::from_micros(index as u64)));
        }
        let text = read(&path);
        let rows = rows(&text);
        assert_eq!(rows.len(), Phase::ALL.len());
        let mut last = 0u64;
        for (index, (row, phase)) in rows.iter().zip(Phase::ALL).enumerate() {
            assert_eq!(row.len(), 4, "row {row:?}");
            let timestamp: u64 = row[0].parse().expect("timestamp is an integer");
            assert!(timestamp >= last, "timestamps must not go back");
            last = timestamp;
            assert_eq!(row[1], "probe");
            assert_eq!(row[2], phase.name());
            let duration: u64 = row[3].parse().expect("duration is an integer");
            // Durations are whole microseconds: index 0 is exactly 0, the rest
            // are small but bounded.
            assert_eq!(duration, index as u64);
            assert!(duration < 1_000_000);
        }
    }

    #[test]
    fn event_names_cannot_break_the_csv() {
        let path = scratch("latency-csv.csv");
        let _ = std::fs::remove_file(&path);
        let log = LatencyLog::open(&path).expect("open");
        assert!(log.record("a,b\nc\rd", Phase::Edit, Duration::from_micros(3)));
        let text = read(&path);
        let row = rows(&text).pop().expect("row");
        assert_eq!(row.len(), 4);
        assert_eq!(row[1], "a_b_c_d");
        assert_eq!(row[2], "edit");
    }

    #[test]
    fn the_cap_is_a_hard_bound_with_one_marker() {
        let path = scratch("latency-cap.csv");
        let _ = std::fs::remove_file(&path);
        let log = LatencyLog::open_with_cap(&path, header_len() + 40).expect("open");
        let cap = log.cap();
        let mut written = 0;
        for _ in 0..20 {
            if log.record("probe", Phase::Event, Duration::from_micros(1)) {
                written += 1;
            }
        }
        assert!(written > 0, "some rows fit");
        assert!(log.is_stopped(), "the log stops at the cap");
        assert!(!log.record("probe", Phase::Event, Duration::from_micros(1)));
        let text = read(&path);
        assert!(text.contains(LATENCY_CAP_MARKER), "one cap marker:\n{text}");
        assert_eq!(text.matches(LATENCY_CAP_MARKER).count(), 1);
        let size = std::fs::metadata(&path).expect("live exists").len();
        assert!(size <= cap, "the file is bounded: {size} <= {cap}");
        assert_eq!(rows(&text).len(), written, "no row is lost");
    }

    #[test]
    fn a_cap_below_the_header_still_keeps_the_header_and_drops_rows() {
        let path = scratch("latency-tiny.csv");
        let _ = std::fs::remove_file(&path);
        let log = LatencyLog::open_with_cap(&path, 10).expect("open");
        assert!(
            log.cap() >= header_len(),
            "the cap is clamped to the header"
        );
        assert!(!log.record("probe", Phase::Event, Duration::from_micros(1)));
        let text = read(&path);
        assert!(text.starts_with(LATENCY_HEADER));
        assert!(rows(&text).is_empty());
    }

    #[test]
    fn a_torn_last_row_does_not_glue_the_next_one() {
        let path = scratch("latency-torn.csv");
        std::fs::write(
            &path,
            format!("{LATENCY_HEADER}\n{LATENCY_COLUMNS}\n123,key,event"),
        )
        .expect("torn file");
        let log = LatencyLog::open(&path).expect("open");
        assert!(log.record("new", Phase::Event, Duration::from_micros(1)));
        let text = read(&path);
        let last = text.lines().last().expect("line");
        assert_eq!(last.split(',').count(), 4, "the new row is whole: {last:?}");
        assert!(!last.contains("event123"), "not glued to the fragment");
    }

    #[test]
    fn open_on_a_directory_fails() {
        let dir = scratch("latency-dir");
        std::fs::create_dir_all(&dir).expect("dir");
        assert!(LatencyLog::open(&dir).is_err());
    }

    #[test]
    fn setup_reports_an_unopenable_path() {
        let dir = scratch("latency-setup-dir");
        std::fs::create_dir_all(&dir).expect("dir");
        let setup = setup(Some(dir.as_os_str()));
        assert!(setup.log.is_none());
        let error = setup.error.expect("an error message");
        assert!(
            error.contains(LATENCY_LOG_ENV),
            "error names the variable: {error}"
        );
    }

    #[test]
    fn setup_is_quiet_without_a_value() {
        for value in [None, Some(OsStr::new(""))] {
            let setup = setup(value);
            assert!(setup.log.is_none());
            assert!(setup.error.is_none());
        }
        let path = scratch("latency-setup.csv");
        let _ = std::fs::remove_file(&path);
        let setup = setup(Some(path.as_os_str()));
        assert!(setup.log.is_some());
        assert!(setup.error.is_none());
    }

    #[test]
    fn env_path_handles_unset_empty_and_set() {
        assert_eq!(env_path(None), None);
        assert_eq!(env_path(Some(OsStr::new(""))), None);
        assert_eq!(
            env_path(Some(OsStr::new("/tmp/latency.csv"))),
            Some(PathBuf::from("/tmp/latency.csv"))
        );
    }
}
