//! Panic reporting: record every panic and show it even without a console.
//!
//! The release binary is a GUI subsystem executable, so a panic normally
//! vanishes: no console, no window, just a process that exits.
//! [`install_panic_hook`] replaces the default hook with one that
//!
//! 1. formats the panic with its identity (Kern version, process id, thread
//!    and Unix time), message, source location and - when `RUST_BACKTRACE`
//!    enables capture - a backtrace,
//! 2. appends it to a log file in one write ([`panic_log_path`], overridable
//!    with [`PANIC_LOG_ENV`]),
//! 3. writes it to stderr (ignored when there is no stderr), and
//! 4. hands it to a display callback, so the Win32 host can show a message box.
//!
//! The display callback runs on a joined helper thread, never on the
//! panicking one: a message box pumps a nested message loop, and the panic may
//! have happened while the Win32 host holds a `&mut Host` borrow - re-entering
//! the window procedure there would alias it. The callback's own panic is
//! caught on that thread (a report while a report is displayed is suppressed
//! instead of recursing).
//!
//! The hook is installed at most once per process ([`std::sync::Once`]): a
//! second call is a no-op and returns `false`. The previous hook is
//! deliberately not chained - the default hook would print the same panic
//! again, and a hook that panics aborts the process.
//!
//! # Location
//!
//! The log is per-user state, not configuration:
//!
//! - Windows: `%LOCALAPPDATA%\Kern\panic.log`
//! - Unix: `$XDG_STATE_HOME/kern/panic.log`, else
//!   `$HOME/.local/state/kern/panic.log`
//!
//! [`panic_log_path_for`] is the pure selection (platform plus the four
//! variables), so both platforms' rules are tested on any host without
//! mutating the process environment. Empty and relative base directories
//! count as unset, like [`crate::config_path_for`].

use std::ffi::OsStr;
use std::io::Write;
use std::panic::PanicHookInfo;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Once};

use crate::config::Platform;

/// Set while a report is being displayed: a panic in the display callback (or
/// on another thread at the same time) must not start a second display.
static REPORTING: AtomicBool = AtomicBool::new(false);

/// The environment variable that overrides the panic log path.
///
/// Any non-empty value is used verbatim (absolute or relative); a directory
/// that does not exist is created on the first panic.
pub const PANIC_LOG_ENV: &str = "KERN_PANIC_LOG";

/// File name of the panic log.
pub const PANIC_LOG_FILE_NAME: &str = "panic.log";

/// Log directory name under the Unix state directory.
pub const PANIC_DIR_NAME: &str = "kern";

/// Log directory name under `%LOCALAPPDATA%` on Windows (the product name).
pub const PANIC_DIR_NAME_WINDOWS: &str = "Kern";

/// The panic log path for `platform` from the given environment values.
///
/// Empty and relative values count as unset (a relative base directory would
/// put the log under the current working directory). Windows uses
/// `%LOCALAPPDATA%`; Unix prefers `$XDG_STATE_HOME` and falls back to
/// `$HOME/.local/state`. `None` when the platform's variables are unset: the
/// panic is still shown and printed, just not recorded.
pub fn panic_log_path_for(
    platform: Platform,
    local_appdata: Option<&OsStr>,
    xdg_state_home: Option<&OsStr>,
    home: Option<&OsStr>,
) -> Option<PathBuf> {
    fn absolute(value: Option<&OsStr>) -> Option<&Path> {
        value
            .filter(|value| !value.is_empty())
            .map(Path::new)
            .filter(|path| path.is_absolute())
    }
    match platform {
        Platform::Windows => absolute(local_appdata)
            .map(|base| base.join(PANIC_DIR_NAME_WINDOWS).join(PANIC_LOG_FILE_NAME)),
        Platform::Unix => absolute(xdg_state_home)
            .map(|base| base.join(PANIC_DIR_NAME).join(PANIC_LOG_FILE_NAME))
            .or_else(|| {
                absolute(home).map(|home| {
                    home.join(".local")
                        .join("state")
                        .join(PANIC_DIR_NAME)
                        .join(PANIC_LOG_FILE_NAME)
                })
            }),
    }
}

/// The panic log path of this process, from the environment.
///
/// [`PANIC_LOG_ENV`] wins when set and non-empty; otherwise the platform rule
/// of [`panic_log_path_for`] applies.
pub fn panic_log_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os(PANIC_LOG_ENV).filter(|value| !value.is_empty()) {
        return Some(PathBuf::from(path));
    }
    panic_log_path_for(
        Platform::current(),
        std::env::var_os("LOCALAPPDATA").as_deref(),
        std::env::var_os("XDG_STATE_HOME").as_deref(),
        std::env::var_os("HOME").as_deref(),
    )
}

/// The identity prefix of one record: version, process, thread and time.
///
/// The log is append-only and shared by every thread and every running
/// instance of the app, so a record without identity cannot be attributed or
/// ordered. The thread is `name/ThreadId(n)` (or just the id for an unnamed
/// thread); the time is seconds since the Unix epoch (`0` if the clock reads
/// before it) - a coarse but dependency-free stamp, enough to order crashes.
pub fn panic_identity() -> String {
    let thread = std::thread::current();
    let thread = match thread.name() {
        Some(name) => format!("{name}/{:?}", thread.id()),
        None => format!("{:?}", thread.id()),
    };
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0);
    format!(
        "Kern {} pid {} thread {thread} unix {seconds}s",
        env!("CARGO_PKG_VERSION"),
        std::process::id(),
    )
}

/// The one log record for a panic: identity, where it happened, what it said,
/// and either the captured backtrace or the hint that would enable one.
///
/// `location` is the panic's `file:line:column`, `None` when unknown;
/// `backtrace` is the rendered [`std::backtrace::Backtrace`] when capture was
/// enabled, `None` otherwise (then the hint is honest: setting
/// `RUST_BACKTRACE=1` makes the *next* record carry one).
pub fn format_panic_record(
    identity: &str,
    message: &str,
    location: Option<&str>,
    backtrace: Option<&str>,
) -> String {
    let location = location.unwrap_or("<unknown location>");
    let mut record = format!("{identity}\npanic at {location}: {message}");
    match backtrace {
        Some(backtrace) => {
            record.push('\n');
            record.push_str(backtrace.trim_end());
        }
        None => record.push_str(
            "\nhint: set RUST_BACKTRACE=1 before launching for a backtrace in the next record",
        ),
    }
    record
}

/// The current backtrace as text, when `RUST_BACKTRACE` enables capture.
///
/// `Backtrace::capture` honours the variable (`1` short, `full` full) and
/// costs nothing when it is unset; `None` lets the record say how to get one
/// instead of promising one that will not appear.
fn captured_backtrace() -> Option<String> {
    let backtrace = std::backtrace::Backtrace::capture();
    match backtrace.status() {
        std::backtrace::BacktraceStatus::Captured => Some(backtrace.to_string()),
        _ => None,
    }
}

/// Append `record` as one line to the log at `path`, creating its directory.
///
/// Returns the I/O error instead of panicking: this runs inside a panic hook,
/// where a second panic aborts the process. The whole line is assembled first
/// and written once, under a process-wide lock, so records of concurrent
/// panics cannot interleave.
pub fn append_panic_record(path: &Path, record: &str) -> std::io::Result<()> {
    // The whole line is assembled before anything is locked or written.
    let mut line = String::with_capacity(record.len() + 1);
    line.push_str(record);
    line.push('\n');
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    // Serializes threads of this process; the critical section is only the
    // open/append/sync. A poisoned lock is only a poisoned guard, never
    // poisoned data: keep going.
    static APPEND_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = APPEND_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    file.write_all(line.as_bytes())?;
    // A panic may be followed by an abort: make the record durable now.
    file.sync_all()
}

/// The message of a panic payload: `panic!("literal")` and `panic!("{x}")`
/// carry different types.
fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_string()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "<non-string panic payload>".to_string()
    }
}

/// The hook body: one record, written everywhere it can go.
///
/// This function itself never panics, and an unwritable log is reported in
/// the shown text instead of being lost. The display runs on a joined helper
/// thread, so a callback that pumps messages (a Win32 message box) cannot
/// re-enter the panicking thread's stack, and a callback that panics cannot
/// abort the process: its panic is caught on the helper thread, where the
/// nested hook sees [`REPORTING`] and stays out of the way.
fn report_panic(
    info: &PanicHookInfo<'_>,
    log_path: Option<&Path>,
    show: &Arc<dyn Fn(&str) + Send + Sync>,
) {
    let location = info.location().map(ToString::to_string);
    let record = format_panic_record(
        &panic_identity(),
        &panic_message(info.payload()),
        location.as_deref(),
        captured_backtrace().as_deref(),
    );
    let log_error = log_path.and_then(|path| append_panic_record(path, &record).err());
    // Direct write, error ignored: a GUI binary usually has no stderr, and
    // `eprintln!` would panic on a failed write - inside the panic hook.
    let _ = std::io::stderr().write_all(format!("{record}\n").as_bytes());
    let mut shown = format!("Kern hit a problem and may close.\n\n{record}");
    match (log_path, log_error) {
        (Some(path), Some(error)) => shown.push_str(&format!(
            "\n\nThe panic log could not be written to {}: {error}",
            path.display()
        )),
        (Some(path), None) => shown.push_str(&format!(
            "\n\nThe details were written to:\n{}",
            path.display()
        )),
        (None, _) => {}
    }
    if REPORTING.swap(true, Ordering::SeqCst) {
        // A report is already on screen (or the display callback is
        // unwinding): never recurse into another one.
        let _ = std::io::stderr().write_all(b"panic while reporting a panic\n");
        return;
    }
    let display = Arc::clone(show);
    let thread_shown = shown.clone();
    let spawned = std::thread::Builder::new()
        .name("kern-panic".to_string())
        .spawn(move || {
            let _ =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| display(&thread_shown)));
        });
    match spawned {
        Ok(handle) => {
            let _ = handle.join();
        }
        // No thread available (resource exhaustion): display inline, the
        // only remaining option. It can no longer be made panic-safe.
        Err(_) => show(&shown),
    }
    REPORTING.store(false, Ordering::SeqCst);
}

/// Install the panic hook once; `true` when this call installed it.
///
/// `log_path` is where panics are appended (`None`: not recorded) and `show`
/// displays the report - the Win32 host opens a message box because the
/// release build has no console. Later calls do nothing (the first
/// installation's path and callback stay in effect), which keeps a second
/// caller from duplicating log entries or chaining hooks.
pub fn install_panic_hook(
    log_path: Option<PathBuf>,
    show: impl Fn(&str) + Send + Sync + 'static,
) -> bool {
    static INSTALL: Once = Once::new();
    let mut installed = false;
    INSTALL.call_once(|| {
        let show: Arc<dyn Fn(&str) + Send + Sync> = Arc::new(show);
        std::panic::set_hook(Box::new(move |info| {
            report_panic(info, log_path.as_deref(), &show);
        }));
        installed = true;
    });
    installed
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    #[test]
    fn log_path_follows_the_platform_state_directory() {
        // The selection logic is platform-explicit; the path syntax that
        // counts as absolute is the host's, so tests use host-absolute bases.
        let base = |name: &str| {
            if cfg!(windows) {
                OsString::from(format!(r"C:\{name}"))
            } else {
                OsString::from(format!("/{name}"))
            }
        };
        let local = base("local-appdata");
        let state = base("xdg-state");
        let home = base("home");
        assert_eq!(
            panic_log_path_for(Platform::Windows, Some(&local), Some(&state), Some(&home)),
            Some(
                Path::new(&local)
                    .join(PANIC_DIR_NAME_WINDOWS)
                    .join(PANIC_LOG_FILE_NAME)
            ),
            "Windows uses LOCALAPPDATA, not APPDATA or XDG"
        );
        assert_eq!(
            panic_log_path_for(Platform::Unix, Some(&local), Some(&state), Some(&home)),
            Some(
                Path::new(&state)
                    .join(PANIC_DIR_NAME)
                    .join(PANIC_LOG_FILE_NAME)
            ),
            "Unix prefers XDG_STATE_HOME"
        );
        assert_eq!(
            panic_log_path_for(Platform::Unix, Some(&local), None, Some(&home)),
            Some(
                Path::new(&home)
                    .join(".local")
                    .join("state")
                    .join(PANIC_DIR_NAME)
                    .join(PANIC_LOG_FILE_NAME)
            ),
            "Unix falls back to HOME/.local/state"
        );
        // Empty and relative bases are unset, both platforms.
        let empty = OsString::new();
        let relative = OsString::from("relative");
        for value in [&empty, &relative] {
            let value = value.as_os_str();
            assert_eq!(
                panic_log_path_for(Platform::Windows, Some(value), Some(value), Some(value)),
                None
            );
            assert_eq!(
                panic_log_path_for(Platform::Unix, Some(value), Some(value), Some(value)),
                None
            );
        }
        // Missing variables: no path, never a panic.
        assert_eq!(panic_log_path_for(Platform::Unix, None, None, None), None);
        assert_eq!(
            panic_log_path_for(Platform::Windows, None, None, None),
            None
        );
    }

    #[test]
    fn a_record_names_the_identity_location_message_and_backtrace() {
        let identity = "Kern 9.9.9 pid 42 thread main/ThreadId(1) unix 1700s";
        let with_hint = format_panic_record(
            identity,
            "index out of bounds",
            Some("src/app.rs:12:5"),
            None,
        );
        assert!(with_hint.starts_with(identity), "{with_hint}");
        assert!(
            with_hint.contains("panic at src/app.rs:12:5"),
            "{with_hint}"
        );
        assert!(with_hint.contains("index out of bounds"), "{with_hint}");
        assert!(with_hint.contains("RUST_BACKTRACE=1"), "{with_hint}");
        // With a backtrace there is no dead hint: the frames are there.
        let captured = format_panic_record(
            identity,
            "boom",
            Some("src/x.rs:1:1"),
            Some("stack backtrace:\n   0: kern_shell::x\n"),
        );
        assert!(captured.contains("0: kern_shell::x"), "{captured}");
        assert!(!captured.contains("RUST_BACKTRACE=1"), "{captured}");
        let unknown = format_panic_record(identity, "boom", None, None);
        assert!(unknown.contains("<unknown location>"), "{unknown}");
    }

    #[test]
    fn the_identity_names_the_build_process_thread_and_time() {
        let identity = panic_identity();
        assert!(identity.contains(env!("CARGO_PKG_VERSION")), "{identity}");
        assert!(
            identity.contains(&format!("pid {}", std::process::id())),
            "{identity}"
        );
        assert!(identity.contains("thread "), "{identity}");
        assert!(identity.contains("unix "), "{identity}");
    }

    #[test]
    fn payloads_of_both_string_types_are_read() {
        let literal: &(dyn std::any::Any + Send) = &"static message";
        assert_eq!(panic_message(literal), "static message");
        let owned: &(dyn std::any::Any + Send) = &String::from("owned 42");
        assert_eq!(panic_message(owned), "owned 42");
        let other: &(dyn std::any::Any + Send) = &42u32;
        assert_eq!(panic_message(other), "<non-string panic payload>");
    }

    /// A fresh directory under the unit's repo scratch root (never `/tmp`).
    ///
    /// The counter makes it unique per invocation: a pid-only name is reused
    /// after pid recycling and the append-mode log would carry old content
    /// into the exact-content assertion.
    fn scratch_dir(name: &str) -> PathBuf {
        use std::sync::atomic::AtomicU64;
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../.swarm/scratch/KU-win-037");
        let dir = root.join(format!(
            "{name}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).expect("create scratch dir");
        dir
    }

    #[test]
    fn appending_creates_the_directory_and_never_truncates() {
        let dir = scratch_dir("panic-hook-append");
        let path = dir.join("nested").join("panic.log");
        append_panic_record(&path, "first").expect("first record");
        append_panic_record(&path, "second").expect("second record");
        let text = std::fs::read_to_string(&path).expect("read log");
        assert_eq!(text, "first\nsecond\n");
    }
}
