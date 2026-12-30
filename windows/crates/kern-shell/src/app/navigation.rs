//! Desktop Ctrl+click resolves local documents inside Kern. The OS opener
//! receives only a separately validated web or mail address.
use super::*;
use crate::document_path::{percent_decode, relative_path, DocumentFile, PathError};
use std::fs;
use std::io::{self, Read};

/// A relative Markdown or text link resolved against its source document.
/// The host selects a matching tab or creates one, then sends this target
/// only to that editor. No source selection or file state travels with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentLink {
    path: PathBuf,
    file: DocumentFile,
    fragment: Option<String>,
}

impl DocumentLink {
    /// The path to match against the host's open tabs.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Encoded heading after the hash. An empty fragment requests the top.
    pub fn fragment(&self) -> Option<&str> {
        self.fragment.as_deref()
    }

    fn resolve(dir: &Path, relative: &str, fragment: Option<&str>) -> Result<Self, String> {
        let path = relative_path(Some(dir), relative).map_err(path_error)?;
        let file = DocumentFile::resolve(dir, &path).map_err(path_error)?;
        if !document_name(&file.path) || !file.path.is_file() {
            return Err(LOCAL_ONLY.into());
        }
        Ok(Self {
            path: file.display_path(dir),
            file,
            fragment: fragment.map(str::to_owned),
        })
    }

    fn read(&self) -> io::Result<(Vec<u8>, Option<files::Stamp>)> {
        let path = &self.file.path;
        let mut input = fs::File::open(path)?;
        let metadata = input.metadata()?;
        if !metadata.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Expected a document file",
            ));
        }
        self.file
            .verify(&input, &metadata)
            .map_err(|err| io::Error::new(io::ErrorKind::PermissionDenied, path_error(err)))?;
        let mut bytes = Vec::new();
        input.read_to_end(&mut bytes)?;
        Ok((bytes, files::Stamp::from_metadata(&metadata).ok()))
    }
}

const LOCAL_ONLY: &str = "Kern opens only Markdown and text links inside this document’s folder";

fn path_error(error: PathError) -> String {
    match error {
        PathError::Io(path, error) => {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            format!("Could not open {name} ({error})")
        }
        _ => LOCAL_ONLY.into(),
    }
}

// Markdown types declared by Kern plus plain text.
fn document_name(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|suffix| {
            ["md", "markdown", "mdown", "mkd", "txt", "text"]
                .iter()
                .any(|ext| suffix.eq_ignore_ascii_case(ext))
        })
}

fn bare_host(authority: &str) -> bool {
    let host = if let Some((host, port)) = authority.split_once(':') {
        if port.is_empty()
            || !port.bytes().all(|c| c.is_ascii_digit())
            || port.parse::<u16>().is_err()
        {
            return false;
        }
        host
    } else {
        authority
    };
    if host.eq_ignore_ascii_case("localhost") || host.parse::<std::net::Ipv4Addr>().is_ok() {
        return true;
    }
    let Some((_, tld)) = host.rsplit_once('.') else {
        return false;
    };
    if tld.chars().count() < 2 || !tld.chars().all(char::is_alphabetic) {
        return false;
    }
    host.split('.').all(|label| {
        !label.is_empty()
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label.chars().all(|c| c == '-' || c.is_alphanumeric())
    })
}

pub(super) enum Target {
    Document(Box<DocumentLink>),
    External(String),
}

pub(super) fn destination(document: Option<&Path>, url: String) -> Result<Target, String> {
    // An explicit scheme is handled by the existing allowlist. A bare
    // host with a port can look like a scheme, so let it through below.
    let scheme = split_scheme(&url);
    if scheme.is_some_and(|(name, rest)| {
        rest.starts_with("//")
            || ALLOWED_LINK_SCHEMES
                .iter()
                .any(|s| name.eq_ignore_ascii_case(s))
    }) {
        return Ok(Target::External(url));
    }
    let (base, fragment) = url
        .split_once('#')
        .map_or((url.as_str(), None), |(p, f)| (p, Some(f)));
    let raw = base.split_once('?').map_or(base, |(p, _)| p);
    let (authority, tail) = raw.split_once('/').map_or((raw, false), |(h, _)| (h, true));
    let decoded;
    let relative = if raw.contains('%') {
        decoded = percent_decode(raw);
        decoded.as_str()
    } else {
        raw
    };
    let local = document_name(Path::new(relative));
    if (tail || !local) && bare_host(authority) {
        // A bare name can also denote a file beside the source document.
        // Never offer that filename to an external handler. A domain with
        // a path is a web link. Use ./ to name a dotted local folder.
        if !tail
            && !authority.contains(':')
            && document
                .and_then(Path::parent)
                .is_some_and(|dir| fs::symlink_metadata(dir.join(authority)).is_ok())
        {
            return Err(LOCAL_ONLY.into());
        }
        return Ok(Target::External(format!("https://{url}")));
    }
    if scheme.is_some() {
        return Ok(Target::External(url));
    }
    if !local || relative.chars().any(char::is_control) || relative.ends_with(['/', '\\']) {
        return Err(LOCAL_ONLY.into());
    }
    let dir = document
        .and_then(Path::parent)
        .ok_or_else(|| "Save this document before opening a relative link".to_string())?;
    let link = DocumentLink::resolve(dir, relative, fragment)?;
    Ok(Target::Document(Box::new(link)))
}

impl<M: TextMetrics + Clone> App<M> {
    pub(super) fn follow_heading(&mut self, fragment: &str, effects: &mut Vec<Effect>) {
        if let Some(target) = self.anchors.target(
            self.state.index(),
            self.state.markdown_definitions(),
            fragment,
        ) {
            self.jump_to_heading(target);
        } else {
            self.status_message = Some("Heading not found in this document".into());
        }
        effects.push(Effect::Repaint);
    }

    /// Only a pristine tab may acquire another document without a prompt.
    pub(crate) fn can_reuse_tab(&self) -> bool {
        self.path.is_none()
            && !self.is_dirty()
            && self.state.index().text_buffer().len_bytes() == 0
            && !self.state.can_undo()
            && !self.state.can_redo()
    }

    pub(super) fn follow_document(&mut self, link: DocumentLink, effects: &mut Vec<Effect>) {
        if let Some(current) = self.path() {
            // An open, possibly edited file is authoritative. A late event
            // addressed to a different tab must leave it untouched.
            let key = |p: &Path| crate::config::recent_key(&p.to_string_lossy());
            if key(current) != key(link.path()) {
                return;
            }
        } else if self.can_reuse_tab() {
            let start = self.latency_start();
            let loaded = link.read();
            match loaded {
                Ok((bytes, stamp)) => {
                    let recents = self.config.recent_files.clone();
                    self.open_bytes(link.path, bytes, stamp);
                    self.latency_record("open_file", Phase::Open, start);
                    self.persist_recents(recents, effects);
                    effects.push(Effect::Repaint);
                }
                Err(error) => {
                    self.open_failed(&link.path, error, effects);
                    return;
                }
            }
        } else {
            return;
        }
        if let Some(fragment) = link.fragment {
            self.follow_heading(&fragment, effects);
        }
    }
}
