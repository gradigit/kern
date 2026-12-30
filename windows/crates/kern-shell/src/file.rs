//! Atomic file writes: a save must never truncate a good file.
//!
//! [`write_atomic_bytes`] writes the new contents to a sibling temp file,
//! syncs it, and only then installs it over the target. A crash or error
//! before the install leaves the original untouched. [`write_atomic`] is the
//! UTF-8 text shorthand.
//!
//! # Policy
//!
//! - **Identity.** The path is resolved first, so saving through a symlink
//!   updates the file behind it instead of replacing the link. Hard links are
//!   *not* preserved: a save replaces one directory entry, so another name for
//!   the old inode keeps the old content (atomic replace and in-place update
//!   are mutually exclusive). Special files (FIFOs, devices) are replaced by a
//!   regular file; saving a document onto one is not a supported flow.
//! - **Metadata.** On Unix the target's permission bits are applied to the
//!   temp *before* the content is written, so a private file never widens. On
//!   Windows, Kern requests metadata merging with `ReplaceFileW`. ACL
//!   and attribute merge failures are tolerated. New files inherit defaults.
//! - **Recovery.** On Windows the old file stays in a reserved sibling
//!   directory until replacement succeeds. A failed restore reports its
//!   location and never overwrites a concurrent writer.
//! - **Temps.** The temp name is short and fixed-width
//!   (`.kern-save-<pid>-<counter>.tmp`), independent of the target name, so a
//!   saveable name stays saveable. A write that fails removes its temp: retries
//!   never accumulate copies of the document. A crash can still leave one.
//! - **External changes** are checked by the shell before a document save.
//!   This low-level primitive replaces the destination unconditionally.

use std::fs::File;
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Distinguishes temp files of concurrent writes within one process.
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Compare an open document's last save point with the current file. A
/// replacement file can be arbitrarily large. Never allocate based on its
/// size, and keep the common UTF-8 case in the existing rope chunks.
pub(crate) fn file_matches(
    path: &Path,
    size: usize,
    check: impl FnOnce(&mut FileComparison) -> io::Result<bool>,
) -> io::Result<bool> {
    let meta = match path.metadata() {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    if !meta.is_file() || meta.len() != size as u64 {
        return Ok(false);
    }
    let reader = match File::open(path) {
        Ok(file) => BufReader::with_capacity(size.clamp(8 * 1024, 256 * 1024), file),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    let mut file = FileComparison(reader);
    Ok(check(&mut file)? && file.0.fill_buf()?.is_empty())
}

/// Compare consecutive byte slices, including ones borrowed from a reusable
/// encoding buffer. The caller can stop at the first mismatched chunk.
pub(crate) struct FileComparison(BufReader<File>);

impl FileComparison {
    pub(crate) fn matches(&mut self, mut chunk: &[u8]) -> io::Result<bool> {
        while !chunk.is_empty() {
            let actual = self.0.fill_buf()?;
            let count = actual.len().min(chunk.len());
            if count == 0 || actual[..count] != chunk[..count] {
                return Ok(false);
            }
            self.0.consume(count);
            chunk = &chunk[count..];
        }
        Ok(true)
    }
}

/// Write `contents` to `path` atomically: a sibling temp file is written and
/// synced, then installed over the target.
///
/// On error the original is kept at its target or at the recovery path
/// in the error. A failed write removes its staging file.
pub fn write_atomic(path: &Path, contents: &str) -> io::Result<()> {
    write_atomic_bytes(path, contents.as_bytes())
}

/// Write `contents` bytes to `path` atomically, the form an encoded save uses.
///
/// Same policy as [`write_atomic`]: the temp is written and synced first, the
/// install is the only step that touches the target, and a failed write
/// removes its temp.
pub fn write_atomic_bytes(path: &Path, contents: &[u8]) -> io::Result<()> {
    prepare_write(path, contents)?.install()
}

/// A synchronized sibling temporary. Only the owner of the matching live
/// editor revision may install it. A stale result just drops the temporary.
#[derive(Debug)]
pub(crate) struct PreparedWrite {
    path: PathBuf,
    temp: Option<PathBuf>,
    #[cfg(windows)]
    recovery: Option<recovery::Reservation>,
}

impl Drop for PreparedWrite {
    fn drop(&mut self) {
        if let Some(path) = self.temp.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

impl PreparedWrite {
    pub(crate) fn target(&self) -> &Path {
        &self.path
    }
    /// Keep the owner alive until the caller can afford cleanup. An
    /// autosave releases its short installation lock before deleting files.
    pub(crate) fn install(&mut self) -> io::Result<()> {
        let path = &self.path;
        let temp = self
            .temp
            .as_ref()
            .ok_or_else(|| io::Error::other("save already installed"))?;
        #[cfg(windows)]
        if let Some(recovery) = self.recovery.as_mut() {
            recovery.replace(temp, path)?;
        } else if path.try_exists()? {
            // A previously missing target appeared during staging.
            recovery::Reservation::new(path)?.replace(temp, path)?;
        } else {
            std::fs::rename(temp, path)?;
        }
        #[cfg(not(windows))]
        std::fs::rename(temp, path)?;
        self.temp = None;
        // Best effort after commit. The rename already happened, so a
        // directory sync failure must not be reported as an unsaved file.
        #[cfg(unix)]
        if let Some(parent) = path.parent() {
            if let Ok(directory) = File::open(parent) {
                let _ = directory.sync_all();
            }
        }
        Ok(())
    }
}

pub(crate) fn prepare_write(path: &Path, contents: &[u8]) -> io::Result<PreparedWrite> {
    let target = resolve(path);
    for _ in 0..32 {
        let temp = temp_path(&target)?;
        match create_temp(&temp) {
            Ok(file) => return stage(target, temp, file, contents),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "no unused save temporary filename",
    ))
}

/// Resolve the final path so a save writes through symlinks.
///
/// The file itself is resolved when it exists; for a new file (Save As) the
/// parent directory is resolved and the name kept.
pub(crate) fn resolve(path: &Path) -> PathBuf {
    if let Ok(resolved) = std::fs::canonicalize(path) {
        return resolved;
    }
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => {
            let parent = if parent.as_os_str().is_empty() {
                Path::new(".")
            } else {
                parent
            };
            match std::fs::canonicalize(parent) {
                Ok(parent) => parent.join(name),
                Err(_) => path.to_path_buf(),
            }
        }
        _ => path.to_path_buf(),
    }
}

/// The sibling temp path a write to `path` goes through.
///
/// It lives in the target's own directory so the final install stays on one
/// filesystem (a cross-device rename is not atomic and can fail), and its name
/// does not grow with the target's.
fn temp_path(path: &Path) -> io::Result<PathBuf> {
    if path.file_name().is_none() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} has no file name to save to", path.display()),
        ));
    }
    let parent = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    Ok(parent.join(format!(
        ".kern-save-{}-{}.tmp",
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    )))
}

/// The write itself, with the temp path explicit so tests can force failures
/// at each stage.
#[cfg(test)]
fn write_atomic_via(path: &Path, temp: &Path, contents: &[u8]) -> io::Result<()> {
    stage(
        path.to_owned(),
        temp.to_owned(),
        create_temp(temp)?,
        contents,
    )?
    .install()
}

// Never truncate or clean up a pre-existing file, even a stale temp from
// a previous run with the same PID. Only a successful create grants ownership.
fn create_temp(temp: &Path) -> io::Result<File> {
    let mut options = File::options();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.write(true).create_new(true).open(temp)
}

fn stage(path: PathBuf, temp: PathBuf, file: File, contents: &[u8]) -> io::Result<PreparedWrite> {
    let pending = PreparedWrite {
        path,
        temp: Some(temp),
        #[cfg(windows)]
        recovery: None,
    };
    // Drop the handle before the temporary's cleanup guard on every exit.
    let mut file = file;
    #[cfg(unix)]
    if let Ok(metadata) = std::fs::metadata(&pending.path) {
        file.set_permissions(metadata.permissions())?;
    }
    file.write_all(contents)?;
    file.sync_all()?;
    drop(file);
    #[cfg(windows)]
    if pending.path.try_exists()? {
        let mut pending = pending;
        pending.recovery = Some(recovery::Reservation::new(&pending.path)?);
        return Ok(pending);
    }
    Ok(pending)
}

#[cfg(windows)]
mod recovery;

/// A save error with an intact original at a different location. Autosave
/// must deliver the path even if the document changes before the next tick.
#[derive(Debug)]
pub(crate) struct Retained {
    original: PathBuf,
    save: io::Error,
    restore: io::Error,
}

impl std::fmt::Display for Retained {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}\n\nKern could not restore the original file ({}).\nYou can recover it from\n{}",
            self.save,
            self.restore,
            self.original.display()
        )
    }
}

impl std::error::Error for Retained {}

pub(crate) fn recovery_message(error: &io::Error) -> Option<String> {
    error.get_ref()?.is::<Retained>().then(|| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dirs::scratch_dir;

    /// The temp files left in `dir` by this helper.
    fn temp_files_in(dir: &Path) -> Vec<String> {
        std::fs::read_dir(dir)
            .expect("read scratch dir")
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with(".kern-save-"))
            .collect()
    }

    #[test]
    fn a_reused_process_id_cannot_reuse_a_file_fixture() {
        let first = scratch_dir("recycled");
        std::fs::write(first.join("document.md"), "existing").unwrap();
        let second = scratch_dir("recycled");
        assert_ne!(first, second);
        assert!(!second.join("document.md").exists());
        assert_eq!(
            std::fs::read(first.join("document.md")).unwrap(),
            b"existing"
        );
    }

    #[test]
    fn replaces_the_target_and_leaves_no_temp_file() {
        let dir = scratch_dir("replace");
        let path = dir.join("replace.md");
        std::fs::write(&path, "old contents").expect("write fixture");
        write_atomic(&path, "new contents").expect("atomic write");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new contents");
        assert!(
            temp_files_in(&dir).is_empty(),
            "the temp is installed away: {:?}",
            temp_files_in(&dir)
        );
    }

    #[test]
    fn creates_a_missing_file() {
        let dir = scratch_dir("create");
        let path = dir.join("created.md");
        write_atomic(&path, "hello").expect("atomic write");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "hello");
    }

    #[test]
    fn an_empty_document_is_written() {
        let dir = scratch_dir("empty");
        let path = dir.join("empty.md");
        std::fs::write(&path, "was not empty").expect("write fixture");
        write_atomic(&path, "").expect("atomic write");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "");
    }

    #[test]
    fn non_utf8_contents_are_written_exactly() {
        let dir = scratch_dir("bytes");
        let path = dir.join("utf16.md");
        // UTF-16 LE "hi" with a BOM: not valid UTF-8, so the byte form is the
        // only honest way to save it.
        let contents = [0xFF, 0xFE, b'h', 0x00, b'i', 0x00];
        write_atomic_bytes(&path, &contents).expect("atomic write");
        assert_eq!(std::fs::read(&path).unwrap(), contents);
    }

    #[test]
    fn a_temp_collision_never_overwrites_or_removes_another_file() {
        let dir = scratch_dir("collision");
        let path = dir.join("document.md");
        let temp = dir.join("occupied.tmp");
        std::fs::write(&path, "original").unwrap();
        std::fs::write(&temp, "unrelated").unwrap();
        let error = write_atomic_via(&path, &temp, b"replacement").unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&path).unwrap(), b"original");
        assert_eq!(std::fs::read(&temp).unwrap(), b"unrelated");
    }

    #[test]
    fn a_failed_temp_write_leaves_the_original_intact() {
        let dir = scratch_dir("temp-failure");
        let path = dir.join("intact.md");
        std::fs::write(&path, "original").expect("write fixture");
        // The temp lives in a directory that does not exist: creating it fails
        // before anything touches the target.
        let temp = dir.join("no-such-dir").join("nested").join("temp.md");
        let error = write_atomic_via(&path, &temp, b"replacement").expect_err("write fails");
        assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "original");
    }

    #[test]
    fn a_failed_install_leaves_the_original_intact() {
        let dir = scratch_dir("install-failure");
        let target = dir.join("target-dir");
        std::fs::create_dir_all(&target).expect("create directory target");
        // The temp write succeeds, but a file cannot be installed over a
        // directory: the last step fails.
        let temp = dir.join("temp.md");
        let error = write_atomic_via(&target, &temp, b"replacement").expect_err("install fails");
        assert!(target.is_dir(), "the original target is untouched: {error}");
        assert!(!temp.exists(), "the failed write removes its temp");
    }

    #[test]
    fn repeated_failures_do_not_accumulate_temps() {
        let dir = scratch_dir("bounded");
        let target = dir.join("target-dir");
        std::fs::create_dir_all(&target).expect("create directory target");
        let path = dir.join("document.md");
        for _ in 0..3 {
            let temp = temp_path(&path).unwrap();
            assert!(write_atomic_via(&target, &temp, b"document contents").is_err());
        }
        assert!(
            temp_files_in(&dir).is_empty(),
            "no copies accumulate: {:?}",
            temp_files_in(&dir)
        );
    }

    #[test]
    fn a_path_without_a_file_name_is_rejected() {
        let error = write_atomic(Path::new("/"), "x").expect_err("no file name");
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    }

    #[test]
    fn the_temp_file_is_a_short_sibling_of_the_target() {
        let dir = scratch_dir("sibling");
        let path = dir.join("sibling.md");
        let temp = temp_path(&path).unwrap();
        assert_eq!(temp.parent(), path.parent(), "same directory, same volume");
        let name = temp.file_name().unwrap().to_string_lossy().into_owned();
        assert!(
            name.starts_with(".kern-save-"),
            "temp names the writer: {name}"
        );
        assert!(name.ends_with(".tmp"), "temp is recognisable: {name}");
        assert!(
            !name.contains("sibling"),
            "the temp does not grow with the target name: {name}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_save_keeps_the_target_permissions() {
        use std::os::unix::fs::PermissionsExt;

        let dir = scratch_dir("permissions");
        let path = dir.join("private.md");
        std::fs::write(&path, "old").expect("write fixture");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
            .expect("restrict fixture");
        write_atomic(&path, "new").expect("atomic write");
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "a save keeps the file's protection");
    }

    #[cfg(unix)]
    #[test]
    fn a_save_writes_through_a_symlink() {
        let dir = scratch_dir("symlink");
        let target = dir.join("real.md");
        std::fs::write(&target, "old target").expect("write fixture");
        let link = dir.join("link.md");
        std::os::unix::fs::symlink(&target, &link).expect("create link");

        write_atomic(&link, "new contents").expect("atomic write");

        assert!(
            std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink(),
            "the link survives"
        );
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "new contents");
    }

    #[cfg(unix)]
    #[test]
    fn a_long_name_still_saves() {
        let dir = scratch_dir("long-name");
        let path = dir.join(format!("{}.md", "a".repeat(240)));
        std::fs::write(&path, "old").expect("write fixture");
        write_atomic(&path, "new").expect("a saveable name stays saveable");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
    }
}
