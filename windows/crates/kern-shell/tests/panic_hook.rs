//! The process panic hook: one installed hook records one panic with its
//! identity, shows it, and a second installation changes nothing.
//!
//! The hook is process-global, so this is a single test in its own integration
//! test binary (each integration test file runs as its own process, separate
//! from the unit tests and from the other integration tests).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use kern_shell::install_panic_hook;

/// A fresh directory under the unit's repo scratch root (never `/tmp`).
///
/// The counter makes it unique per invocation: a pid-only name is reused
/// after pid recycling and the append-mode log would carry old content into
/// the exact-count assertions.
fn scratch_dir(name: &str) -> PathBuf {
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
fn the_hook_logs_shows_and_installs_once() {
    let dir = scratch_dir("panic-hook");
    let log = dir.join("panic.log");
    let shown = Arc::new(Mutex::new(Vec::<String>::new()));
    let sink = Arc::clone(&shown);
    assert!(
        install_panic_hook(Some(log.clone()), move |summary| {
            sink.lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push(summary.to_string());
        }),
        "the first installation takes effect"
    );

    // A second installation is a no-op: its path is never written and the
    // first callback stays the one that runs.
    let second_log = dir.join("second.log");
    assert!(
        !install_panic_hook(Some(second_log.clone()), |_| panic!(
            "second hook must not run"
        )),
        "installing twice must not chain or replace the hook"
    );

    let caught = std::panic::catch_unwind(|| panic!("boom {}", 37));
    assert!(caught.is_err(), "the panic still unwinds");

    let log_text = std::fs::read_to_string(&log).expect("the panic was recorded");
    assert_eq!(log_text.matches("panic at").count(), 1, "{log_text}");
    assert!(log_text.contains("boom 37"), "{log_text}");
    assert!(
        log_text.contains("panic_hook.rs"),
        "the record names its source location: {log_text}"
    );
    // Identity: build version, process, thread and time.
    assert!(log_text.contains(env!("CARGO_PKG_VERSION")), "{log_text}");
    assert!(
        log_text.contains(&format!("pid {}", std::process::id())),
        "{log_text}"
    );
    assert!(log_text.contains("thread "), "{log_text}");
    assert!(log_text.contains("unix "), "{log_text}");
    // The hint is only printed when no backtrace was captured, so one of the
    // two is always there - never a promise of a backtrace that does not come.
    assert!(
        log_text.contains("RUST_BACKTRACE=1") || log_text.contains("stack backtrace:"),
        "{log_text}"
    );

    assert!(
        !second_log.exists(),
        "the second installation wrote nothing"
    );

    let shown = shown
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    assert_eq!(shown.len(), 1, "one panic, one display: {shown:?}");
    assert!(shown[0].contains("boom 37"), "{}", shown[0]);
    assert!(
        shown[0].contains(&log.display().to_string()),
        "the display names the log file: {}",
        shown[0]
    );
}
