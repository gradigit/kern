//! A misbehaving panic display must not turn a crash into an abort.
//!
//! The display callback runs on the hook's helper thread, where its panic is
//! caught; the nested hook sees that a report is being shown and does not
//! recurse. This is a separate integration binary because the hook is
//! process-global and installs once.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use kern_shell::install_panic_hook;

/// A fresh directory under the unit's repo scratch root (never `/tmp`).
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
fn a_panicking_display_callback_is_contained() {
    let log = scratch_dir("panic-hook-display").join("panic.log");
    let calls = Arc::new(AtomicUsize::new(0));
    let shown = Arc::new(Mutex::new(Vec::<String>::new()));
    let sink = Arc::clone(&shown);
    let counter = Arc::clone(&calls);
    assert!(install_panic_hook(Some(log.clone()), move |summary| {
        if counter.fetch_add(1, Ordering::SeqCst) == 0 {
            panic!("the display callback misbehaves");
        }
        sink.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(summary.to_string());
    }));

    // The first panic's display panics on the helper thread: it is caught
    // there, so this unwinds normally instead of aborting the process.
    let first = std::panic::catch_unwind(|| panic!("first panic"));
    assert!(first.is_err());
    // The hook is still usable: the second panic displays normally.
    let second = std::panic::catch_unwind(|| panic!("second panic"));
    assert!(second.is_err());

    let shown = shown
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    assert_eq!(
        shown.len(),
        1,
        "only the second display completed: {shown:?}"
    );
    assert!(shown[0].contains("second panic"), "{}", shown[0]);

    let log_text = std::fs::read_to_string(&log).expect("the panics were recorded");
    assert!(log_text.contains("first panic"), "{log_text}");
    assert!(log_text.contains("second panic"), "{log_text}");
    assert!(
        log_text.contains("the display callback misbehaves"),
        "the callback's own panic is recorded, not lost: {log_text}"
    );
}
