//! Relative Markdown destinations share one folder boundary. Validate the
//! syntax before scheduling work and the opened file before reading bytes.

use std::fs::{self, File, Metadata};
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub(crate) enum PathError {
    Nul,
    NetworkPath,
    OutsideDocument,
    DriveRelative,
    RemoteScheme(String),
    NoDocumentDirectory,
    Io(PathBuf, io::Error),
}

/// Percent-decode `text` as a URI reference (`%20` is a space).
///
/// Invalid escapes are kept literally, and the decoded bytes are read as UTF-8
/// (invalid sequences become replacement chars).
pub fn percent_decode(text: &str) -> String {
    fn hex(byte: u8) -> Option<u8> {
        match byte {
            b'0'..=b'9' => Some(byte - b'0'),
            b'a'..=b'f' => Some(byte - b'a' + 10),
            b'A'..=b'F' => Some(byte - b'A' + 10),
            _ => None,
        }
    }
    if !text.contains('%') {
        return text.to_owned();
    }
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            if let (Some(high), Some(low)) = (hex(bytes[index + 1]), hex(bytes[index + 2])) {
                out.push(high << 4 | low);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8(out)
        .unwrap_or_else(|invalid| String::from_utf8_lossy(invalid.as_bytes()).into_owned())
}

/// Resolve dot segments in a decoded path. No filesystem calls here.
pub(crate) fn relative_path(
    document_dir: Option<&Path>,
    destination: &str,
) -> Result<PathBuf, PathError> {
    if destination.contains('\0') {
        return Err(PathError::Nul);
    }
    if matches!(destination.as_bytes(), [b'/' | b'\\', b'/' | b'\\', ..]) {
        return Err(PathError::NetworkPath);
    }
    if destination.starts_with(['/', '\\', '~']) {
        return Err(PathError::OutsideDocument);
    }
    // A colon cannot be part of a Windows filename. Reject URL schemes,
    // streams, and drive prefixes even in later components before push()
    // can replace the base directory.
    if let Some((prefix, _)) = destination.split_once(':') {
        if prefix.len() == 1 && prefix.as_bytes()[0].is_ascii_alphabetic() {
            return Err(PathError::DriveRelative);
        }
        return Err(PathError::RemoteScheme(prefix.to_ascii_lowercase()));
    }
    let mut path = document_dir
        .ok_or(PathError::NoDocumentDirectory)?
        .to_owned();
    let mut depth = 0;
    for part in destination.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." if depth == 0 => return Err(PathError::OutsideDocument),
            ".." => {
                path.pop();
                depth -= 1;
            }
            name => {
                path.push(name);
                depth += 1;
            }
        }
    }
    Ok(path)
}

/// Canonical locations are kept apart from the names shown in the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DocumentFile {
    root: PathBuf,
    pub path: PathBuf,
}

fn canonical(path: &Path) -> Result<PathBuf, PathError> {
    fs::canonicalize(path).map_err(|e| PathError::Io(path.to_owned(), e))
}

impl DocumentFile {
    pub fn resolve(dir: &Path, path: &Path) -> Result<Self, PathError> {
        let root = canonical(if dir.as_os_str().is_empty() {
            Path::new(".")
        } else {
            dir
        })?;
        let path = canonical(path)?;
        if !path.starts_with(&root) {
            return Err(PathError::OutsideDocument);
        }
        Ok(Self { root, path })
    }

    /// Use a normal path for the title, recent files, and tab identity.
    /// The relative suffix is taken from the resolved target, so a link
    /// inside the folder cannot redirect later saves via its original alias.
    pub fn display_path(&self, dir: &Path) -> PathBuf {
        dir.join(
            self.path
                .strip_prefix(&self.root)
                .expect("resolved in document folder"),
        )
    }

    /// A link or junction can change between resolution and open. Validate
    /// the handle supplying the file stamp and bytes.
    pub fn verify(&self, _file: &File, _metadata: &Metadata) -> Result<(), PathError> {
        #[cfg(windows)]
        {
            let resolved = final_path(_file).map_err(|e| PathError::Io(self.path.clone(), e))?;
            if !resolved.starts_with(&self.root) {
                return Err(PathError::OutsideDocument);
            }
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let resolved = canonical(&self.path)?;
            if !resolved.starts_with(&self.root) {
                return Err(PathError::OutsideDocument);
            }
            let current = fs::metadata(&resolved).map_err(|e| PathError::Io(resolved, e))?;
            if (current.dev(), current.ino()) != (_metadata.dev(), _metadata.ino()) {
                return Err(PathError::OutsideDocument);
            }
        }
        Ok(())
    }
}

#[cfg(windows)]
fn final_path(file: &std::fs::File) -> io::Result<PathBuf> {
    use std::ffi::OsString;
    use std::os::windows::{ffi::OsStringExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::GetFinalPathNameByHandleW;

    // Flags 0 request the same normalized DOS path as fs::canonicalize.
    let mut buf = vec![0u16; 512];
    loop {
        // SAFETY: the file handle is live, and the buffer length is in UTF-16 units.
        let n = unsafe {
            GetFinalPathNameByHandleW(file.as_raw_handle(), buf.as_mut_ptr(), buf.len() as u32, 0)
        } as usize;
        if n == 0 {
            return Err(io::Error::last_os_error());
        }
        if n < buf.len() {
            return Ok(OsString::from_wide(&buf[..n]).into());
        }
        // An insufficient buffer returns the required length including NUL.
        buf.resize(n + 1, 0);
    }
}
