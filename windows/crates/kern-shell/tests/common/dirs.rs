use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

/// Reserve a new directory even if the OS recycled a test process ID.
/// Never delete fixtures left by a different run or share their contents.
pub fn scratch_dir(name: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    // Cargo sets CARGO_TARGET_TMPDIR for integration tests but omits it for unit tests.
    let root = option_env!("CARGO_TARGET_TMPDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/tmp"))
        .join("kern-shell");
    std::fs::create_dir_all(&root).expect("create scratch root");
    loop {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = root.join(format!("{name}-{}-{id}", std::process::id()));
        match std::fs::create_dir(&dir) {
            Ok(()) => return dir,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => panic!("create {}: {error}", dir.display()),
        }
    }
}
