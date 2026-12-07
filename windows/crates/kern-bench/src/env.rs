//! Fixture resolution, fixture hashing and environment capture.
//!
//! Every report records *which file* was measured (SHA-256) and *on what*
//! (OS, arch, CPU count, toolchain versions, git commit), so a number can
//! never be detached from the machine that produced it.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const FIXTURE: &str = "test-fixtures/native-editor-benchmark.md";
pub const FIXTURE_ENV: &str = "KERN_BENCH_FIXTURE";

/// Repository root: nearest ancestor of the crate containing `test-fixtures/`.
pub fn repo_root() -> Result<PathBuf, String> {
    let start = Path::new(env!("CARGO_MANIFEST_DIR"));
    start
        .ancestors()
        .find(|dir| dir.join("test-fixtures").is_dir())
        .map(Path::to_path_buf)
        .ok_or_else(|| {
            format!(
                "could not find a repo root with a test-fixtures/ directory above {}",
                start.display()
            )
        })
}

/// Fixture path plus the label recorded in reports.
///
/// `KERN_BENCH_FIXTURE` overrides the default fixture; it may be absolute or
/// relative to the repository root.
pub fn fixture_path(root: &Path) -> (PathBuf, String) {
    match std::env::var_os(FIXTURE_ENV) {
        Some(value) if !value.is_empty() => {
            let label = value.to_string_lossy().into_owned();
            let path = PathBuf::from(value);
            let path = if path.is_absolute() {
                path
            } else {
                root.join(path)
            };
            (path, label)
        }
        _ => (root.join(FIXTURE), FIXTURE.to_string()),
    }
}

/// Lowercase hex SHA-256 of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Machine and toolchain facts recorded with every run.
///
/// This is provenance: the harness records the machine but does not enforce
/// it. Comparing a baseline from another machine is the user's responsibility
/// in v1.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EnvironmentRecord {
    pub os: String,
    pub arch: String,
    pub cpu_count: Option<usize>,
    pub rustc: Option<String>,
    pub cargo: Option<String>,
    pub git_commit: Option<String>,
    pub git_dirty: Option<bool>,
}

/// Capture the environment. Toolchain/git fields are best effort and stay
/// `None` when the tool cannot be run.
pub fn capture_environment(root: &Path) -> EnvironmentRecord {
    EnvironmentRecord {
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        cpu_count: std::thread::available_parallelism()
            .ok()
            .map(|count| count.get()),
        rustc: command_line("rustc", &["--version"]),
        cargo: command_line("cargo", &["--version"]),
        git_commit: git(root, &["rev-parse", "HEAD"]),
        git_dirty: git(root, &["status", "--porcelain"]).map(|out| !out.is_empty()),
    }
}

/// First stdout line of `program args`, trimmed; `None` if it cannot run.
fn command_line(program: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(program).args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let line = text.lines().next()?.trim();
    if line.is_empty() {
        None
    } else {
        Some(line.to_string())
    }
}

fn git(root: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_known_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
