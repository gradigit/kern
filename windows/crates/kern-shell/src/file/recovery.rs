//! ReplaceFileW can leave the old file without its name on failure. Give
//! Windows an explicit destination for it. Reserve a directory atomically
//! so no existing recovery file (including a prior run's) can be replaced.
use super::*;
use std::{fs, os::windows::ffi::OsStrExt, ptr};
use windows_sys::Win32::{
    Foundation::ERROR_UNABLE_TO_MOVE_REPLACEMENT_2,
    Storage::FileSystem::{MoveFileW, ReplaceFileW, REPLACEFILE_IGNORE_MERGE_ERRORS},
};

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

#[derive(Debug)]
pub(super) struct Reservation {
    original: PathBuf,
    committed: bool,
}

impl Reservation {
    pub(super) fn new(path: &Path) -> io::Result<Self> {
        for _ in 0..32 {
            let dir = temp_path(path)?.with_extension("recovery");
            match fs::create_dir(&dir) {
                Ok(()) => {
                    return Ok(Self {
                        original: dir.join(path.file_name().expect("validated by temp_path")),
                        committed: false,
                    })
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "Could not reserve a recovery folder",
        ))
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        // Only an empty folder is ours to remove. A retained original or
        // any unexpected entry must survive.
        if self.committed {
            let _ = fs::remove_file(&self.original);
        }
        if let Some(dir) = self.original.parent() {
            let _ = fs::remove_dir(dir);
        }
    }
}

impl Reservation {
    pub(super) fn replace(&mut self, temp: &Path, path: &Path) -> io::Result<()> {
        self.with_backup(path, |backup| {
            let replaced = wide(path);
            let replacement = wide(temp);
            let backup = wide(backup);
            // SAFETY: all paths are NUL-terminated and valid for this call.
            // The last two parameters are reserved and must be null.
            let ok = unsafe {
                ReplaceFileW(
                    replaced.as_ptr(),
                    replacement.as_ptr(),
                    backup.as_ptr(),
                    REPLACEFILE_IGNORE_MERGE_ERRORS,
                    ptr::null(),
                    ptr::null(),
                )
            };
            if ok == 0 {
                Err(io::Error::last_os_error())
            } else {
                Ok(())
            }
        })
    }

    fn with_backup(
        &mut self,
        path: &Path,
        replace: impl FnOnce(&Path) -> io::Result<()>,
    ) -> io::Result<()> {
        match replace(&self.original) {
            Ok(()) => {
                // Defer cleanup until the caller releases the autosave lock.
                self.committed = true;
                Ok(())
            }
            Err(save) if save.raw_os_error() == Some(ERROR_UNABLE_TO_MOVE_REPLACEMENT_2 as i32) => {
                // 1177 leaves the original under its backup name. MoveFileW
                // fails if a concurrent writer already recreated the target.
                let from = wide(&self.original);
                let to = wide(path);
                // SAFETY: both terminated paths are valid through the call.
                if unsafe { MoveFileW(from.as_ptr(), to.as_ptr()) } != 0 {
                    return Err(save);
                }
                let restore = io::Error::last_os_error();
                Err(io::Error::new(
                    save.kind(),
                    Retained {
                        original: self.original.clone(),
                        save,
                        restore,
                    },
                ))
            }
            // 1175 and (with a backup name) 1176 leave both names intact.
            // Keep the original OS error so settings can retry sharing errors.
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
fn with_backup(path: &Path, replace: impl FnOnce(&Path) -> io::Result<()>) -> io::Result<()> {
    Reservation::new(path)?.with_backup(path, replace)
}

#[cfg(test)]
mod tests;
