//! Markdown image widgets: path policy, raster decode, caching and the
//! metrics wrapper that reserves their size.
//!
//! The Markdown inline model already produces
//! [`WidgetKind::Image`](kern_core::WidgetKind::Image) with the destination,
//! title and alt text; this module turns a destination into pixels:
//!
//! - [`resolve_image_path`] admits document-relative paths. Before reading,
//!   check the resolved folder, target and opened file. Web previews
//!   additionally require an explicit opt-in and HTTPS.
//! - The synchronous [`ImageStore::lookup`] path stats the file first (regular file, size cap),
//!   reads it through a bounded reader and decodes it once per
//!   `(path, mtime, len, identity)` key, caching success or failure.
//! - [`ImageMetrics`] wraps a [`TextMetrics`] and answers
//!   [`TextMetrics::widget_size`] from the store: an image reserves its size
//!   scaled to the column, a missing or undecodable one reserves the
//!   placeholder text's advance and one line.
//!
//! The Windows editor uses [`ImageStore::background`]. Only paint queues
//! visible images. Measurement reads memory and completed requests reflow
//! their own attachments. Web images require a separate, opt-in setting.
mod background;
mod diagrams;
pub(crate) mod official;

pub(crate) fn is_web_widget(widget: &WidgetKind) -> bool {
    matches!(widget, WidgetKind::Image { destination, .. } if background::web(destination))
}

#[cfg(windows)]
mod http;

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::time::SystemTime;

use kern_core::WidgetKind;
use kern_layout::{ShapeStyle, ShapedRun, TextMetrics, WidgetSize};

/// The largest width (pixels) an image may reserve; the default readable
/// column. A store owner sets the real column width as the window changes.
pub const DEFAULT_MAX_IMAGE_WIDTH: f32 = 720.0;

/// The largest decoded dimension (pixels) on either axis: a larger image is
/// scaled down once, before it is cached (never upscaled).
pub const MAX_IMAGE_DIMENSION: u32 = 4096;

/// Frame plus input budget of the standalone decoder. Interactive
/// attachments use the editor's dimension and pixel limits instead.
pub const MAX_DECODE_BYTES: usize = 128 * 1024 * 1024;

/// The largest image file read from disk, checked from metadata before any
/// byte is read.
pub const MAX_IMAGE_FILE_BYTES: u64 = 64 * 1024 * 1024;

/// The most pixel bytes the cache retains before evicting least-recently-used
/// entries.
pub const MAX_CACHE_BYTES: usize = 128 * 1024 * 1024;

/// Failed decodes and tiny rasters retain path keys even without many pixels.
const MAX_CACHE_ENTRIES: usize = 1024;

/// The longest alt text a placeholder shows, in chars.
const PLACEHOLDER_ALT_MAX: usize = 40;

/// One decoded image: capped source pixels as straight RGBA8.
///
/// The pixels are not scaled to the column: the column is applied when the
/// size is reserved and when the painter stretches the bitmap into the cell,
/// so one decode serves every window width.
#[derive(Clone, PartialEq, Eq)]
pub struct DecodedImage {
    /// The file the pixels came from (the resolved local path).
    pub path: PathBuf,
    /// Width in pixels after the [`MAX_IMAGE_DIMENSION`] cap.
    pub width: u32,
    /// Height in pixels after the [`MAX_IMAGE_DIMENSION`] cap.
    pub height: u32,
    /// Straight (non-premultiplied) RGBA8 pixels, row-major, top-down.
    pub rgba: Vec<u8>,
}

impl std::fmt::Debug for DecodedImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DecodedImage")
            .field("path", &self.path)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("bytes", &self.rgba.len())
            .finish()
    }
}

impl DecodedImage {
    /// Height in pixels as a layout length.
    pub fn height_px(&self) -> f32 {
        self.height as f32
    }

    /// Width in pixels as a layout length.
    pub fn width_px(&self) -> f32 {
        self.width as f32
    }

    /// Retained bytes: the pixel buffer plus the path and the value itself.
    fn byte_len(&self) -> usize {
        self.rgba.len() + self.path.as_os_str().len() + std::mem::size_of::<Self>()
    }
}

/// Why a Markdown image destination has no pixels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageError {
    /// The destination is empty or whitespace only.
    EmptyDestination,
    /// The destination names remote content (`http:`, `data:`, ...): only
    /// local files are read.
    RemoteScheme(String),
    /// The destination is a UNC, device or verbatim path (`\\server\share`,
    /// `\\.\pipe`, `//server/share`): network and device I/O stay off.
    NetworkPath,
    /// The destination is drive-relative (`C:foo.png`), which on Windows
    /// resolves against that drive's current directory, not the document's.
    DriveRelative,
    /// The path is rooted or resolves outside the document folder.
    OutsideDocument,
    /// A relative destination in a document with no directory (untitled).
    NoDocumentDirectory,
    /// The path is not a regular file (a directory, pipe, device, ...).
    NotAFile,
    /// The file or the decoded frame exceeds the size budget.
    TooLarge,
    /// The file could not be read (missing, permission, NUL in the path).
    Unreadable(String),
    /// The bytes are not an image format this build decodes.
    UnsupportedFormat,
    /// The widget is not an image at all (a Mermaid diagram, for instance):
    /// the image store has no pixels for it.
    NotAnImage,
    /// The image is malformed or exceeds the decode limits.
    Decode(String),
}

impl std::fmt::Display for ImageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ImageError::EmptyDestination => write!(f, "empty image path"),
            ImageError::RemoteScheme(scheme) => {
                write!(f, "image scheme unavailable ({scheme}:)")
            }
            ImageError::NetworkPath => write!(f, "network and device paths are not supported"),
            ImageError::DriveRelative => {
                write!(f, "drive-relative image paths are not supported")
            }
            ImageError::OutsideDocument => write!(f, "image must be inside the document folder"),
            ImageError::NoDocumentDirectory => {
                write!(f, "relative image path in a document with no directory")
            }
            ImageError::NotAFile => write!(f, "not a regular file"),
            ImageError::TooLarge => write!(f, "image exceeds the size limit"),
            ImageError::Unreadable(message) => write!(f, "cannot read image: {message}"),
            ImageError::UnsupportedFormat => write!(f, "unsupported image format"),
            ImageError::NotAnImage => write!(f, "not an image widget"),
            ImageError::Decode(message) => write!(f, "cannot decode image: {message}"),
        }
    }
}

/// The result of one image-widget lookup: resolved path, pixels and why not.
#[derive(Debug, Clone, Default)]
pub struct ImageLookup {
    /// The resolved local path, when the destination resolved.
    pub path: Option<PathBuf>,
    /// The decoded pixels, when decoding succeeded.
    pub image: Option<Rc<DecodedImage>>,
    /// Why there are no pixels.
    pub error: Option<ImageError>,
}

impl ImageLookup {
    fn ready(path: PathBuf, image: Rc<DecodedImage>) -> Self {
        Self {
            path: Some(path),
            image: Some(image),
            error: None,
        }
    }

    fn failed(path: Option<PathBuf>, error: ImageError) -> Self {
        Self {
            path,
            image: None,
            error: Some(error),
        }
    }
}

/// Counters of one store, for tests and diagnostics.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ImageStats {
    /// Lookups answered from the cache.
    pub hits: usize,
    /// Lookups that had to decode (or remember a failure).
    pub misses: usize,
    /// Successful decodes.
    pub decodes: usize,
    /// Failed decodes.
    pub failures: usize,
    /// Entries evicted by the byte budget.
    pub evictions: usize,
}

/// Cache key: the canonical path, the file identity that invalidates it and
/// the identity of the platform change time.
///
/// The column width is deliberately *not* part of the key: the cached pixels
/// are the capped source image, and the column is applied when they are
/// measured and painted. A window resize therefore never re-decodes.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum CacheKey {
    File {
        path: PathBuf,
        modified: Option<SystemTime>,
        len: u64,
        /// Extra identity beyond mtime+len (a restored file can keep both):
        /// inode and ctime on Unix, file index and change time on Windows.
        identity: (u64, u64),
    },
    // The async store has one current version per exact destination.
    // A URL cannot use Windows path comparison.
    Destination(String),
    // The rendering context (including width bucket) owns this namespace.
    Diagram(std::sync::Arc<str>),
}

/// One cached lookup: pixels, or a remembered failure.
type CacheEntry = Option<Rc<DecodedImage>>;

/// What the last layout measured for one widget: paint draws exactly this.
#[derive(Clone)]
struct LaidOut {
    path: Option<PathBuf>,
    /// Weak so the snapshot never keeps a bitmap alive past the cache budget.
    image: Option<Weak<DecodedImage>>,
}

#[derive(Default)]
struct StoreInner {
    background: Option<background::Queue>,
    remote: bool,
    diagrams: diagrams::Diagrams,
    dpi: u32,
    /// Directory of the open document: relative destinations resolve here.
    document_dir: Option<PathBuf>,
    /// Width cap of the readable column, in pixels.
    max_width: f32,
    /// Decoded images (and remembered failures) by file identity.
    cache: HashMap<CacheKey, CacheEntry>,
    /// LRU order, least recently used first.
    order: VecDeque<CacheKey>,
    /// Retained pixel bytes of `cache`.
    cache_bytes: usize,
    /// What the last layout measured per `(destination, column)`: the paint
    /// plan reads this instead of decoding again, so a file that changed
    /// between layout and paint cannot make the painted rect disagree with
    /// the reserved line height.
    layout_snapshot: HashMap<(String, u32), LaidOut>,
    stats: ImageStats,
    /// Changes whenever a setting that affects reserved sizes changes, so a
    /// metrics fingerprint can include it.
    generation: u64,
}

/// Shared decoded-image cache: cheap to clone, one decode per file version.
///
/// Layout ([`ImageMetrics`]) and paint hold the same store, so an image is
/// decoded once and both see identical pixels and sizes.
#[derive(Clone, Default)]
pub struct ImageStore {
    inner: Rc<RefCell<StoreInner>>,
}

impl std::fmt::Debug for ImageStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let inner = self.inner.borrow();
        f.debug_struct("ImageStore")
            .field("document_dir", &inner.document_dir)
            .field("max_width", &inner.max_width)
            .field("entries", &inner.cache.len())
            .field("bytes", &inner.cache_bytes)
            .field("stats", &inner.stats)
            .finish()
    }
}

impl ImageStore {
    /// An empty store with no document directory and the default column.
    pub fn new() -> Self {
        Self {
            inner: Rc::new(RefCell::new(StoreInner {
                document_dir: None,
                max_width: DEFAULT_MAX_IMAGE_WIDTH,
                dpi: 96,
                ..StoreInner::default()
            })),
        }
    }

    /// The directory relative destinations resolve against.
    pub fn document_dir(&self) -> Option<PathBuf> {
        self.inner.borrow().document_dir.clone()
    }

    /// Set the document directory (the open file's parent, `None` for an
    /// untitled buffer).
    pub fn set_document_dir(&self, dir: Option<PathBuf>) {
        let mut inner = self.inner.borrow_mut();
        if inner.document_dir != dir {
            inner.reset_background();
            inner.document_dir = dir;
            inner.generation += 1;
        }
    }

    /// The host supplies this before it rebuilds the text metrics. Retain
    /// two device pixels per logical pixel for the common 100–200% moves.
    #[cfg(windows)]
    pub(crate) fn set_dpi(&self, dpi: u32) {
        let mut inner = self.inner.borrow_mut();
        let dpi = dpi.max(96);
        if dpi.max(192) != inner.dpi.max(192) {
            inner.reset_background();
        }
        if inner.dpi != dpi {
            inner.dpi = dpi;
            inner.generation += 1;
        }
    }

    /// The width images are scaled to, in pixels.
    pub fn max_width(&self) -> f32 {
        self.inner.borrow().max_width
    }

    /// Set the width images are scaled to (the readable column). A
    /// non-finite or non-positive width is the default.
    pub fn set_max_width(&self, width: f32) {
        let width = if width.is_finite() && width > 0.0 {
            width
        } else {
            DEFAULT_MAX_IMAGE_WIDTH
        };
        let mut inner = self.inner.borrow_mut();
        if inner.max_width != width {
            inner.layout_snapshot.clear();
            inner.adjust_diagram_width(width);
            inner.max_width = width;
            inner.generation += 1;
        }
    }

    /// The counters of this store.
    pub fn stats(&self) -> ImageStats {
        self.inner.borrow().stats
    }

    /// A value that changes when a setting affecting reserved sizes changes.
    pub fn generation(&self) -> u64 {
        self.inner.borrow().generation
    }

    /// Pixel bytes currently retained by the cache.
    pub fn cache_bytes(&self) -> usize {
        self.inner.borrow().cache_bytes
    }

    /// Drop every cached decode (keeps the settings and resets counters).
    pub fn clear(&self) {
        let mut inner = self.inner.borrow_mut();
        inner.reset_background();
        inner.cache.clear();
        inner.order.clear();
        inner.cache_bytes = 0;
        inner.stats = ImageStats::default();
    }

    /// Look up the image of `widget`, decoding it on the first sight of this
    /// file version.
    ///
    /// The cache key is `(canonical path, mtime, len, platform identity)`:
    /// touching the file, replacing it with different content (even at the
    /// same mtime and length) or replacing the inode misses; asking twice for
    /// the same version hits. A failed decode is remembered under the same
    /// key, so a broken image does not retry every frame.
    pub fn lookup(&self, widget: &WidgetKind) -> ImageLookup {
        let WidgetKind::Image { destination, .. } = widget else {
            return ImageLookup::failed(None, ImageError::NotAnImage);
        };
        if self.inner.borrow().background.is_some() {
            return self.lookup_cached(destination);
        }
        let location =
            match LocalImage::resolve(self.inner.borrow().document_dir.as_deref(), destination) {
                Ok(location) => location,
                Err(error) => return ImageLookup::failed(None, error),
            };
        let (key, opened) = match location.open() {
            Ok(pair) => pair,
            Err(error) => return ImageLookup::failed(Some(location.path), error),
        };
        let path = location.path;
        {
            let mut inner = self.inner.borrow_mut();
            if let Some(entry) = inner.cache.get(&key).cloned() {
                inner.stats.hits += 1;
                touch(&mut inner, &key);
                return match entry {
                    Some(image) => ImageLookup::ready(path, image),
                    None => {
                        ImageLookup::failed(Some(path), ImageError::Decode("cached failure".into()))
                    }
                };
            }
        }
        // Decode without holding the borrow: decoding can be slow and must
        // never run under a RefCell that another lookup could re-enter.
        let decoded = opened.decode(&path, Target::Original);
        let mut inner = self.inner.borrow_mut();
        inner.stats.misses += 1;
        match decoded {
            Ok(image) => {
                let image = Rc::new(image);
                inner.stats.decodes += 1;
                insert(&mut inner, key, Some(Rc::clone(&image)));
                ImageLookup::ready(path, image)
            }
            Err(error) => {
                inner.stats.failures += 1;
                insert(&mut inner, key, None);
                ImageLookup::failed(Some(path), error)
            }
        }
    }

    /// The size `image` reserves in the column: its pixels scaled down to
    /// [`max_width`](Self::max_width), never up, at least 1x1.
    pub fn display_size(&self, image: &DecodedImage) -> WidgetSize {
        let inner = self.inner.borrow();
        let (width, height) = if inner.background.is_some() {
            let remote = image.path.to_str().is_some_and(background::web);
            let (w, h) = Target::attachment(inner.dpi, remote).bounds();
            fit(image.width, image.height, w.min(inner.max_width), h)
        } else {
            display_size(image.width, image.height, inner.max_width)
        };
        WidgetSize::new(width as f32, height as f32)
    }

    /// Record what layout measured for `widget`, for the paint plan.
    fn record_layout(&self, widget: &WidgetKind, lookup: &ImageLookup) {
        let WidgetKind::Image { destination, .. } = widget else {
            return;
        };
        let mut inner = self.inner.borrow_mut();
        if inner.background.is_some() {
            return;
        }
        let column = inner.max_width.to_bits();
        inner.layout_snapshot.insert(
            (destination.clone(), column),
            LaidOut {
                path: lookup.path.clone(),
                image: lookup.image.as_ref().map(Rc::downgrade),
            },
        );
    }

    /// The image the last layout measured for `widget` at the current column,
    /// without any filesystem access.
    ///
    /// `None` when the widget was not laid out at this column or the bitmap has
    /// since been evicted: paint then draws the placeholder instead of pixels
    /// that no longer match the reserved cell.
    pub fn layout_image(&self, widget: &WidgetKind) -> Option<(PathBuf, Rc<DecodedImage>)> {
        let WidgetKind::Image { destination, .. } = widget else {
            return None;
        };
        if self.inner.borrow().background.is_some() {
            // Replies and the corresponding reflow share one UI turn, so
            // paint cannot see new pixels with the previous dimensions.
            return self.request(destination);
        }
        let column = self.max_width().to_bits();
        let inner = self.inner.borrow();
        let laid_out = inner.layout_snapshot.get(&(destination.clone(), column))?;
        let path = laid_out.path.clone()?;
        let image = laid_out.image.as_ref()?.upgrade()?;
        Some((path, image))
    }
}

/// The column-scaled size of `width` x `height`: never upscaled, at least
/// 1x1, aspect ratio preserved by one scale factor.
pub fn display_size(width: u32, height: u32, max_width: f32) -> (u32, u32) {
    let max_width = if max_width.is_finite() && max_width > 0.0 {
        max_width
    } else {
        DEFAULT_MAX_IMAGE_WIDTH
    };
    let scale = (max_width / width as f32).min(1.0);
    if scale >= 1.0 || width == 0 || height == 0 {
        return (width.max(1), height.max(1));
    }
    (
        ((width as f32 * scale).round() as u32).max(1),
        ((height as f32 * scale).round() as u32).max(1),
    )
}

/// Move `key` to the most-recently-used end.
fn touch(inner: &mut StoreInner, key: &CacheKey) {
    if inner.order.back() == Some(key) {
        return;
    }
    if let Some(position) = inner.order.iter().position(|entry| entry == key) {
        inner.order.remove(position);
    }
    inner.order.push_back(key.clone());
}

/// Insert one entry, evicting least-recently-used ones over the byte budget.
///
/// The just-inserted entry is never the one evicted (a single image larger
/// than the budget stays cached rather than thrashing).
fn insert(inner: &mut StoreInner, key: CacheKey, entry: CacheEntry) {
    let cost = entry.as_ref().map_or(0, |image| image.byte_len());
    if let Some(old) = inner.cache.insert(key.clone(), entry) {
        inner.cache_bytes = inner
            .cache_bytes
            .saturating_sub(old.as_ref().map_or(0, |i| i.byte_len()));
    } else {
        inner.order.push_back(key);
    }
    inner.cache_bytes += cost;
    while (inner.cache_bytes > MAX_CACHE_BYTES || inner.cache.len() > MAX_CACHE_ENTRIES)
        && inner.cache.len() > 1
    {
        let Some(oldest) = inner.order.pop_front() else {
            break;
        };
        if let Some(evicted) = inner.cache.remove(&oldest) {
            inner.cache_bytes = inner
                .cache_bytes
                .saturating_sub(evicted.as_ref().map_or(0, |image| image.byte_len()));
            if let (Some(queue), CacheKey::Destination(name)) = (&mut inner.background, &oldest) {
                queue.checked.remove(name);
            }
            inner.stats.evictions += 1;
        }
    }
}

/// Keep the document folder with the path. A tab can change directories
/// while the original request is still waiting for a worker.
struct LocalImage {
    dir: PathBuf,
    path: PathBuf,
}

impl LocalImage {
    fn resolve(dir: Option<&Path>, destination: &str) -> Result<Self, ImageError> {
        let path = resolve_image_path(dir, destination)?;
        let dir = dir.ok_or(ImageError::NoDocumentDirectory)?;
        let dir = if dir.as_os_str().is_empty() {
            Path::new(".")
        } else {
            dir
        };
        Ok(Self {
            dir: dir.to_owned(),
            path,
        })
    }

    fn open(&self) -> Result<(CacheKey, RasterFile), ImageError> {
        let root = canonical(&self.dir)?;
        let path = canonical(&self.path)?;
        if !path.starts_with(&root) {
            return Err(ImageError::OutsideDocument);
        }
        let opened = RasterFile::open(&path)?;
        // A link or junction can change between resolution and open. Check
        // the same object that will supply the cache identity and pixels.
        #[cfg(windows)]
        if !final_path(&opened.file)?.starts_with(&root) {
            return Err(ImageError::OutsideDocument);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let resolved = canonical(&path)?;
            if !resolved.starts_with(&root) {
                return Err(ImageError::OutsideDocument);
            }
            let current = std::fs::metadata(&resolved).map_err(|e| unreadable(&resolved, e))?;
            if (current.dev(), current.ino()) != (opened.metadata.dev(), opened.metadata.ino()) {
                return Err(ImageError::OutsideDocument);
            }
        }
        let key = CacheKey::File {
            path,
            modified: opened.metadata.modified().ok(),
            len: opened.metadata.len(),
            identity: file_identity(&opened.file, &opened.metadata),
        };
        Ok((key, opened))
    }
}

fn canonical(path: &Path) -> Result<PathBuf, ImageError> {
    std::fs::canonicalize(path).map_err(|e| unreadable(path, e))
}

#[cfg(windows)]
fn final_path(file: &std::fs::File) -> Result<PathBuf, ImageError> {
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
            return Err(ImageError::Unreadable(
                std::io::Error::last_os_error().to_string(),
            ));
        }
        if n < buf.len() {
            return Ok(OsString::from_wide(&buf[..n]).into());
        }
        // An insufficient buffer returns the required length including NUL.
        buf.resize(n + 1, 0);
    }
}

/// A cheap identity beyond mtime+len, which a restored file can preserve.
fn file_identity(_file: &std::fs::File, metadata: &std::fs::Metadata) -> (u64, u64) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let ctime =
            ((metadata.ctime() as u64) << 32) | (metadata.ctime_nsec() as u64 & 0xffff_ffff);
        (metadata.ino(), ctime)
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            FileBasicInfo, GetFileInformationByHandle, GetFileInformationByHandleEx,
            BY_HANDLE_FILE_INFORMATION, FILE_BASIC_INFO,
        };

        // Some redirected drives synthesize CreationTime from a timestamp
        // updated by reads. Prefer the actual file index and change time.
        // Filesystems which don't implement these queries still get the
        // path, modification time and length checks.
        let fallback = (metadata.creation_time(), 0);
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        let mut basic = FILE_BASIC_INFO::default();
        let handle = _file.as_raw_handle();
        // SAFETY: the file lives through both calls, and each writable
        // output has the exact type and size required by its query.
        unsafe {
            if GetFileInformationByHandle(handle, &mut info) == 0 {
                return fallback;
            }
            let index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
            let changed = if GetFileInformationByHandleEx(
                handle,
                FileBasicInfo,
                (&mut basic as *mut FILE_BASIC_INFO).cast(),
                std::mem::size_of::<FILE_BASIC_INFO>() as u32,
            ) != 0
            {
                basic.ChangeTime as u64
            } else {
                0
            };
            (index, changed)
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = metadata;
        (0, 0)
    }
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
    String::from_utf8_lossy(&out).into_owned()
}

/// Validate a Markdown image path without touching the filesystem. Only
/// relative paths with a document folder are eligible. Resolve dot segments
/// here, then check both real paths on the image worker before reading.
pub fn resolve_image_path(
    document_dir: Option<&Path>,
    destination: &str,
) -> Result<PathBuf, ImageError> {
    let destination = destination.trim();
    if destination.is_empty() {
        return Err(ImageError::EmptyDestination);
    }
    let destination = percent_decode(destination);
    if destination.contains('\0') {
        return Err(ImageError::Unreadable("NUL in the path".into()));
    }
    if matches!(destination.as_bytes(), [b'/' | b'\\', b'/' | b'\\', ..]) {
        return Err(ImageError::NetworkPath);
    }
    if destination.starts_with(['/', '\\', '~']) {
        return Err(ImageError::OutsideDocument);
    }
    // A colon cannot be part of a Windows filename. Reject URL schemes,
    // streams, and drive prefixes even in later components before push()
    // can replace the base directory.
    if let Some((prefix, _)) = destination.split_once(':') {
        if prefix.len() == 1 && prefix.as_bytes()[0].is_ascii_alphabetic() {
            return Err(ImageError::DriveRelative);
        }
        return Err(ImageError::RemoteScheme(prefix.to_ascii_lowercase()));
    }
    let mut path = document_dir
        .ok_or(ImageError::NoDocumentDirectory)?
        .to_owned();
    let mut depth = 0;
    for part in destination.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." if depth == 0 => return Err(ImageError::OutsideDocument),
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

/// The text drawn in place of an image that cannot be shown.
///
/// `[image: alt]` with the first line of the alt text (capped), or `[image]`
/// when the alt is empty. It is also what [`ImageMetrics`] measures the
/// placeholder with, so the text fits its reserved advance exactly.
pub fn placeholder_text(widget: &WidgetKind) -> String {
    match widget {
        WidgetKind::Image { alt, .. } => {
            let alt = alt.lines().next().unwrap_or("").trim();
            let alt: String = alt.chars().take(PLACEHOLDER_ALT_MAX).collect();
            if alt.is_empty() {
                "[image]".to_string()
            } else {
                format!("[image: {alt}]")
            }
        }
        // Diagrams are painted as geometry, never as this placeholder: the
        // arm is total for callers that only have a widget.
        WidgetKind::Mermaid { .. } => "[mermaid diagram]".to_string(),
    }
}

fn unreadable(path: &Path, error: std::io::Error) -> ImageError {
    ImageError::Unreadable(format!("{}: {error}", path.display()))
}

struct RasterFile {
    file: std::fs::File,
    metadata: std::fs::Metadata,
}

impl RasterFile {
    fn open(path: &Path) -> Result<Self, ImageError> {
        fn validate(metadata: &std::fs::Metadata) -> Result<(), ImageError> {
            if !metadata.is_file() {
                return Err(ImageError::NotAFile);
            }
            if metadata.len() > MAX_IMAGE_FILE_BYTES {
                return Err(ImageError::TooLarge);
            }
            Ok(())
        }
        // Exclude pipes and devices before open, then recheck the handle
        // in case the file changed between the stat and open.
        let error = |e| unreadable(path, e);
        validate(&std::fs::metadata(path).map_err(error)?)?;
        let file = std::fs::File::open(path).map_err(error)?;
        let metadata = file.metadata().map_err(error)?;
        validate(&metadata)?;
        Ok(Self { file, metadata })
    }

    fn decode(self, path: &Path, target: Target) -> Result<DecodedImage, ImageError> {
        let mut bytes = Vec::with_capacity(self.metadata.len() as usize + 1);
        self.file
            .take(MAX_IMAGE_FILE_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| unreadable(path, e))?;
        if bytes.len() as u64 > MAX_IMAGE_FILE_BYTES {
            return Err(ImageError::TooLarge);
        }
        decode_bytes(path, &bytes, target)
    }
}

/// Only the renderer's own output cache has no Markdown destination.
fn decode_file(path: &Path, target: Target) -> Result<DecodedImage, ImageError> {
    RasterFile::open(path)?.decode(path, target)
}

fn decode_bytes(path: &Path, bytes: &[u8], target: Target) -> Result<DecodedImage, ImageError> {
    #[cfg(windows)]
    if !is_png(bytes) {
        return wic::decode(path, bytes, target);
    }
    decode_png_to(path, bytes, target)
}

#[cfg(any(windows, test))]
pub(crate) mod raster;
#[cfg(windows)]
mod wic;

/// Whether `bytes` start with the PNG signature.
pub fn is_png(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A])
}

/// Decode PNG bytes to RGBA8, capped at [`MAX_IMAGE_DIMENSION`].
///
/// The PNG crate normalizes every color type to 8-bit RGB/RGBA (palette
/// expands to RGB, tRNS to alpha, 16-bit strips to 8). The frame is validated
/// from the header *before* its buffer is allocated: dimensions, the RGBA
/// expansion, the decoder's output size and the input size together must fit
/// [`MAX_DECODE_BYTES`], so a tiny IHDR cannot drive a huge allocation. A
/// malformed file or one over the budget is an error.
pub fn decode_png(path: &Path, bytes: &[u8]) -> Result<DecodedImage, ImageError> {
    decode_png_to(path, bytes, Target::Original)
}

fn decode_png_to(path: &Path, bytes: &[u8], target: Target) -> Result<DecodedImage, ImageError> {
    if !is_png(bytes) {
        return Err(ImageError::UnsupportedFormat);
    }
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    decoder.set_limits(png::Limits {
        bytes: target.frame_budget(),
    });
    let mut reader = decoder
        .read_info()
        .map_err(|error| ImageError::Decode(error.to_string()))?;
    // Validate before allocating: read_info only checks that the row length
    // times the height fits usize, so an IHDR of 100000x100000 would happily
    // report a 40 GB output buffer.
    let (width, height) = {
        let info = reader.info();
        (info.width, info.height)
    };
    if width == 0 || height == 0 {
        return Err(ImageError::Decode("zero-sized image".into()));
    }
    let rgba_bytes = u128::from(width) * u128::from(height) * 4;
    let output_bytes = reader.output_buffer_size() as u128;
    target.validate(width, height, bytes.len())?;
    if output_bytes > target.frame_budget() as u128 {
        return Err(ImageError::TooLarge);
    }
    // Decode straight into the final allocation. Normalized RGB and
    // grayscale expand from the end, leaving unread samples untouched.
    let mut buffer = vec![0u8; reader.output_buffer_size().max(rgba_bytes as usize)];
    let info = reader
        .next_frame(&mut buffer)
        .map_err(|error| ImageError::Decode(error.to_string()))?;
    drop(reader);
    buffer.truncate(info.buffer_size());
    let rgba = to_rgba(buffer, info.color_type, width, height)?;
    // The dimension cap is a one-time downscale of the source pixels; the
    // column is applied later, so one decode serves every width.
    let (dst_width, dst_height) = target.size(width, height, false);
    let rgba = if (dst_width, dst_height) == (width, height) {
        rgba
    } else {
        scale_rgba(&rgba, width, height, dst_width, dst_height)
    };
    Ok(DecodedImage {
        path: path.to_path_buf(),
        width: dst_width,
        height: dst_height,
        rgba,
    })
}

/// The editor uses the same logical dimensions and original frame limits
/// as MarkdownImageAttachment. Decode once at a size that survives resizes.
/// Keep the public fixed-size decoder for callers without a screen.
#[derive(Clone, Copy)]
enum Target {
    Original,
    Attachment(f32, f32),
}

impl Target {
    fn attachment(dpi: u32, remote: bool) -> Self {
        let scale = dpi as f32 / 96.;
        Self::Attachment(if remote { 560. } else { 760. } * scale, 420. * scale)
    }

    fn bounds(self) -> (f32, f32) {
        let cap = MAX_IMAGE_DIMENSION as f32;
        match self {
            Self::Original => (cap, cap),
            Self::Attachment(w, h) => (w.min(cap), h.min(cap)),
        }
    }

    fn frame_budget(self) -> usize {
        match self {
            Self::Original => MAX_DECODE_BYTES,
            Self::Attachment(..) => 40_000_000 * 4,
        }
    }

    fn validate(self, width: u32, height: u32, input: usize) -> Result<(), ImageError> {
        let bytes = u128::from(width) * u128::from(height) * 4;
        let exceeds = match self {
            Self::Original => bytes + input as u128 > MAX_DECODE_BYTES as u128,
            Self::Attachment(..) => {
                width.max(height) > 12_000 || bytes > self.frame_budget() as u128
            }
        };
        if exceeds {
            Err(ImageError::TooLarge)
        } else {
            Ok(())
        }
    }

    fn size(self, width: u32, height: u32, turn: bool) -> (u32, u32) {
        let (w, h) = self.bounds();
        if turn {
            fit(width, height, h, w)
        } else {
            fit(width, height, w, h)
        }
    }
}

fn fit(width: u32, height: u32, w: f32, h: f32) -> (u32, u32) {
    let scale = (w / width as f32).min(h / height as f32).min(1.0);
    if scale >= 1.0 {
        (width, height)
    } else {
        (
            ((width as f32 * scale).round() as u32).max(1),
            ((height as f32 * scale).round() as u32).max(1),
        )
    }
}

/// Convert one normalized PNG frame to straight RGBA8.
fn to_rgba(
    mut data: Vec<u8>,
    color: png::ColorType,
    width: u32,
    height: u32,
) -> Result<Vec<u8>, ImageError> {
    let pixels = width as usize * height as usize;
    let expected = match color {
        png::ColorType::Grayscale => pixels,
        png::ColorType::GrayscaleAlpha => pixels * 2,
        png::ColorType::Rgb => pixels * 3,
        png::ColorType::Rgba => pixels * 4,
        png::ColorType::Indexed => {
            return Err(ImageError::Decode(
                "indexed frame after normalization".into(),
            ))
        }
    };
    if data.len() < expected {
        return Err(ImageError::Decode(format!(
            "short frame: {} < {expected}",
            data.len()
        )));
    }
    data.resize(pixels * 4, 0);
    if color != png::ColorType::Rgba {
        for i in (0..pixels).rev() {
            let pixel = match color {
                png::ColorType::Grayscale => [data[i], data[i], data[i], 255],
                png::ColorType::GrayscaleAlpha => {
                    [data[2 * i], data[2 * i], data[2 * i], data[2 * i + 1]]
                }
                png::ColorType::Rgb => [data[3 * i], data[3 * i + 1], data[3 * i + 2], 255],
                _ => unreachable!("indexed frames rejected and RGBA returned directly"),
            };
            data[4 * i..4 * i + 4].copy_from_slice(&pixel);
        }
    }
    Ok(data)
}

/// Area-average downscale of straight RGBA8.
///
/// Each destination pixel averages the source rectangle it covers (integer
/// bounds, so no fractional weights). RGB is averaged premultiplied by alpha
/// and divided back out, so a transparent neighbor does not bleed its color
/// into an edge; a fully transparent result keeps zero RGB. Only called to
/// shrink, never to grow.
fn scale_rgba(src: &[u8], width: u32, height: u32, dst_width: u32, dst_height: u32) -> Vec<u8> {
    let mut out = vec![0u8; dst_width as usize * dst_height as usize * 4];
    for y in 0..dst_height {
        let y0 = (u64::from(y) * u64::from(height) / u64::from(dst_height)) as u32;
        let y1 = (u64::from(y + 1) * u64::from(height))
            .div_ceil(u64::from(dst_height))
            .min(u64::from(height)) as u32;
        let y1 = y1.max(y0 + 1).min(height);
        for x in 0..dst_width {
            let x0 = (u64::from(x) * u64::from(width) / u64::from(dst_width)) as u32;
            let x1 = (u64::from(x + 1) * u64::from(width))
                .div_ceil(u64::from(dst_width))
                .min(u64::from(width)) as u32;
            let x1 = x1.max(x0 + 1).min(width);
            let mut alpha_sum = 0u64;
            let mut color_sum = [0u64; 3];
            let mut count = 0u64;
            for sy in y0..y1 {
                let row = sy as usize * width as usize;
                for sx in x0..x1 {
                    let offset = (row + sx as usize) * 4;
                    let alpha = u64::from(src[offset + 3]);
                    alpha_sum += alpha;
                    for (channel, total) in color_sum.iter_mut().enumerate() {
                        *total += u64::from(src[offset + channel]) * alpha;
                    }
                    count += 1;
                }
            }
            let count = count.max(1);
            let offset = (y as usize * dst_width as usize + x as usize) * 4;
            out[offset + 3] = ((alpha_sum + count / 2) / count) as u8;
            for (channel, total) in color_sum.iter().enumerate() {
                out[offset + channel] =
                    (total + alpha_sum / 2).checked_div(alpha_sum).unwrap_or(0) as u8;
            }
        }
    }
    out
}

/// Text metrics that adds image widget geometry to a base backend.
///
/// Every measurement delegates to the base metrics; only
/// [`widget_size`](TextMetrics::widget_size) is answered from the shared
/// [`ImageStore`]: a decodable image reserves its column-scaled size, and a
/// missing or broken one reserves exactly the placeholder text's advance and
/// one line, so the placeholder drawn by the paint plan fits its cell.
///
/// `generation` is the store generation this value was built at, frozen so
/// [`fingerprint`](TextMetrics::fingerprint) can report a difference after the
/// store changed (the store itself is shared, so comparing live values would
/// hide the change from [`LayoutEngine::set_metrics`](kern_layout::LayoutEngine::set_metrics)).
#[derive(Debug, Clone)]
pub struct ImageMetrics<M> {
    base: M,
    images: ImageStore,
    generation: u64,
}

impl<M> ImageMetrics<M> {
    /// `base` measuring text, with image widgets sized from `images`.
    pub fn new(base: M, images: ImageStore) -> Self {
        let generation = images.generation();
        Self {
            base,
            images,
            generation,
        }
    }

    /// The wrapped text metrics.
    pub fn base(&self) -> &M {
        &self.base
    }

    /// The shared image store.
    pub fn images(&self) -> &ImageStore {
        &self.images
    }
}

impl<M: TextMetrics + Clone> TextMetrics for ImageMetrics<M> {
    fn document_layout(&self) -> bool {
        self.base.document_layout()
    }

    fn indent_columns(&self) -> usize {
        self.base.indent_columns()
    }

    fn advance(&self, ch: char) -> f32 {
        self.base.advance(ch)
    }

    fn advance_styled(&self, ch: char, style: ShapeStyle) -> f32 {
        self.base.advance_styled(ch, style)
    }

    fn widget_advance(&self, widget: &WidgetKind) -> f32 {
        // One source of widget geometry: anything asking for the advance gets
        // the width of the size layout uses.
        self.widget_size(widget).width
    }

    fn widget_size(&self, widget: &WidgetKind) -> WidgetSize {
        if let WidgetKind::Mermaid { diagram } = widget {
            if let Some(image) = self.images.official_image(diagram, false) {
                let (w, h) = fit(
                    image.width,
                    image.height,
                    self.images.max_width(),
                    kern_layout::MAX_DIAGRAM_HEIGHT,
                );
                return WidgetSize::new(w as f32, h as f32);
            }
            return self.images.diagram_layout(self, diagram).size();
        }
        let lookup = self.images.lookup(widget);
        // Pin what layout measured: paint reads this snapshot, never a fresh
        // decode, so a file changing mid-frame cannot desync the cell.
        self.images.record_layout(widget, &lookup);
        match &lookup.image {
            Some(image) => self.images.display_size(image),
            None => WidgetSize::new(
                self.base.run_advance(&placeholder_text(widget)),
                self.base.line_height(),
            ),
        }
    }

    fn line_height(&self) -> f32 {
        self.base.line_height()
    }

    fn ascent(&self) -> f32 {
        self.base.ascent()
    }

    fn tab_advance(&self, x: f32) -> f32 {
        self.base.tab_advance(x)
    }

    fn break_opportunities(&self, text: &str) -> Vec<usize> {
        self.base.break_opportunities(text)
    }

    fn run_advance(&self, text: &str) -> f32 {
        self.base.run_advance(text)
    }

    fn cluster_starts(&self, text: &str) -> Vec<usize> {
        self.base.cluster_starts(text)
    }

    fn shape(&self, text: &str) -> ShapedRun {
        self.base.shape(text)
    }

    fn shape_styled(&self, text: &str, style: ShapeStyle) -> ShapedRun {
        self.base.shape_styled(text, style)
    }

    /// The base fingerprint folded with the frozen store generation: two
    /// metrics built at the same store state measure widgets identically,
    /// and a column or document-directory change never compares equal to the
    /// old value.
    fn fingerprint(&self) -> Option<u64> {
        self.base.fingerprint().map(|hash| {
            hash.wrapping_mul(0x0000_0100_0000_01b3)
                .wrapping_add(self.generation)
        })
    }

    /// A copy built at the store's current generation: after the document
    /// directory or column changed, handing this to
    /// [`LayoutEngine::set_metrics`](kern_layout::LayoutEngine::set_metrics)
    /// forces the re-measure a stale layout needs.
    fn refreshed(&self) -> Option<Self> {
        Some(Self {
            base: self.base.clone(),
            images: self.images.clone(),
            generation: self.images.generation(),
        })
    }
}

impl<M: crate::metrics::ConfigMetrics> crate::metrics::ConfigMetrics for ImageMetrics<M> {
    /// A settings change rebuilds the base backend (font size, tab width) and
    /// keeps the same image store: decoded images are settings-independent
    /// pixels, only the column they are scaled to can change.
    fn with_config(&self, config: &crate::config::Config) -> Option<Self> {
        Some(Self::new(
            self.base.with_config(config)?,
            self.images.clone(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A minimal PNG encoder for tests: 8-bit RGBA written by the `png` crate.
    fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut out, width, height);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().expect("png header");
            writer.write_image_data(rgba).expect("png data");
        }
        out
    }

    /// Signature, IHDR of `width` x `height` RGBA, a bogus IDAT, IEND - enough
    /// for `read_info` to accept the header and report a frame size.
    fn ihdr_only_png(width: u32, height: u32) -> Vec<u8> {
        fn crc32(bytes: &[u8]) -> u32 {
            let mut crc = 0xFFFF_FFFFu32;
            for &byte in bytes {
                crc ^= u32::from(byte);
                for _ in 0..8 {
                    let mask = (crc & 1).wrapping_neg();
                    crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
                }
            }
            !crc
        }
        fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
            out.extend_from_slice(&(data.len() as u32).to_be_bytes());
            out.extend_from_slice(kind);
            out.extend_from_slice(data);
            let mut crc_input = kind.to_vec();
            crc_input.extend_from_slice(data);
            out.extend_from_slice(&crc32(&crc_input).to_be_bytes());
        }
        let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&width.to_be_bytes());
        ihdr.extend_from_slice(&height.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        chunk(&mut out, b"IHDR", &ihdr);
        chunk(&mut out, b"IDAT", &[0u8; 16]);
        chunk(&mut out, b"IEND", &[]);
        out
    }

    #[test]
    fn normalized_png_channels_expand_in_the_original_allocation() {
        use png::ColorType::*;
        for (color, raw, want) in [
            (Grayscale, vec![7, 13], vec![7, 7, 7, 255, 13, 13, 13, 255]),
            (
                GrayscaleAlpha,
                vec![2, 3, 4, 5],
                vec![2, 2, 2, 3, 4, 4, 4, 5],
            ),
            (
                Rgb,
                vec![1, 2, 3, 4, 5, 6],
                vec![1, 2, 3, 255, 4, 5, 6, 255],
            ),
            (
                Rgba,
                vec![1, 2, 3, 4, 5, 6, 7, 8],
                vec![1, 2, 3, 4, 5, 6, 7, 8],
            ),
        ] {
            let mut buffer = Vec::with_capacity(8);
            buffer.extend(raw);
            let before = buffer.as_ptr();
            let rgba = to_rgba(buffer, color, 2, 1).unwrap();
            assert_eq!(rgba, want);
            assert_eq!(rgba.as_ptr(), before);
        }
        assert!(to_rgba(vec![0; 5], Rgb, 2, 1).is_err());
    }

    fn scratch(name: &str) -> PathBuf {
        crate::test_dirs::scratch_dir("image").join(name)
    }

    fn image_widget(destination: &str, alt: &str) -> WidgetKind {
        WidgetKind::Image {
            destination: destination.to_string(),
            title: None,
            alt: alt.to_string(),
        }
    }

    #[test]
    fn a_generated_png_decodes_to_its_pixels() {
        // 2x2: red, green / blue, white.
        let rgba = [
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
        ];
        let bytes = encode_png(2, 2, &rgba);
        let decoded = decode_png(Path::new("generated.png"), &bytes).expect("decode");
        assert_eq!(decoded.width, 2);
        assert_eq!(decoded.height, 2);
        assert_eq!(decoded.rgba, rgba);
    }

    #[test]
    fn a_malformed_png_is_an_error() {
        let mut bytes = encode_png(2, 2, &[0u8; 16]);
        let len = bytes.len();
        bytes[len / 2] ^= 0xFF;
        let error = decode_png(Path::new("broken.png"), &bytes).unwrap_err();
        assert!(matches!(error, ImageError::Decode(_)), "{error:?}");
        assert_eq!(
            decode_png(Path::new("text.png"), b"not an image").unwrap_err(),
            ImageError::UnsupportedFormat
        );
    }

    #[test]
    fn a_huge_ihdr_is_rejected_before_allocation() {
        // 100000x100000 RGBA is a 40 GB frame: the header alone is a few
        // hundred bytes. It must be refused without trying to allocate.
        let huge = ihdr_only_png(100_000, 100_000);
        assert_eq!(
            decode_png(Path::new("bomb.png"), &huge).unwrap_err(),
            ImageError::TooLarge
        );
        // 8192x8192 RGBA is 256 MiB, twice the decode budget.
        let over = ihdr_only_png(8192, 8192);
        assert_eq!(
            decode_png(Path::new("bomb.png"), &over).unwrap_err(),
            ImageError::TooLarge
        );
    }

    #[test]
    fn a_missing_file_looks_up_as_a_failure() {
        let store = ImageStore::new();
        store.set_document_dir(Some(scratch("missing-dir")));
        let lookup = store.lookup(&image_widget("does-not-exist.png", "gone"));
        assert!(lookup.image.is_none());
        assert!(matches!(lookup.error, Some(ImageError::Unreadable(_))));
        assert_eq!(store.stats().decodes, 0);
    }

    #[test]
    fn a_non_regular_file_is_rejected() {
        // A directory stands in for every non-regular file (a FIFO would hang
        // if it were opened, which is exactly what is prevented).
        let dir = scratch("non-regular.png");
        std::fs::create_dir_all(&dir).expect("create dir");
        let store = ImageStore::new();
        store.set_document_dir(dir.parent().map(Path::to_path_buf));
        let name = dir.file_name().unwrap().to_string_lossy();
        let lookup = store.lookup(&image_widget(&name, "dir"));
        assert_eq!(lookup.error, Some(ImageError::NotAFile));
        assert_eq!(store.stats().decodes, 0);
    }

    #[test]
    fn an_oversized_file_is_rejected_from_metadata_before_reading() {
        let path = scratch("too-big.png");
        let file = std::fs::File::create(&path).expect("create");
        file.set_len(MAX_IMAGE_FILE_BYTES + 1).expect("sparse len");
        drop(file);
        let store = ImageStore::new();
        store.set_document_dir(path.parent().map(Path::to_path_buf));
        let name = path.file_name().unwrap().to_string_lossy();
        let lookup = store.lookup(&image_widget(&name, "big"));
        assert_eq!(lookup.error, Some(ImageError::TooLarge));
        assert_eq!(store.stats().decodes, 0);
    }

    #[test]
    fn changing_folders_retires_the_previous_layout_snapshot() {
        let dir = scratch("layout-snapshot");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.png"), encode_png(1, 1, &[1, 2, 3, 255])).unwrap();
        let widget = image_widget("a.png", "one");
        let store = ImageStore::new();
        store.set_document_dir(Some(dir));
        let layout = store.lookup(&widget);
        store.record_layout(&widget, &layout);
        assert!(store.layout_image(&widget).is_some());
        store.set_document_dir(None);
        assert!(store.layout_image(&widget).is_none());
        assert!(layout.image.is_some());
    }

    #[cfg(windows)]
    #[test]
    fn rechecking_a_retargeted_junction_retires_pixels_from_the_old_folder() {
        use std::{fs, process::Command, sync::mpsc, time::Duration};
        // An NTFS junction needs a local drive even when the checkout is
        // on a redirected share. Only this test owns the temporary tree.
        struct Fixture(PathBuf);
        impl Drop for Fixture {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("kern-preview-{}-{nonce}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let fixture = Fixture(root);
        let dir = fixture.0.join("docs");
        for folder in [dir.join("local"), fixture.0.join("docs-other")] {
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("a.png"), encode_png(1, 1, &[1, 2, 3, 255])).unwrap();
        }
        let link = |target: &str| {
            let output = Command::new("cmd.exe")
                .current_dir(&dir)
                .args(["/D", "/C", "mklink", "/J", "pictures", target])
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
        };
        link("local");
        let (wake, notices) = mpsc::channel();
        let store = ImageStore::background(move || wake.send(()).unwrap());
        store.set_document_dir(Some(dir.clone()));
        let name = "pictures/a.png";
        let refresh = || {
            notices
                .recv_timeout(Duration::from_secs(5))
                .expect("image worker");
            assert!(!store.take_changes().0.is_empty());
        };
        assert!(store.request(name).is_none());
        refresh();
        assert!(store.request(name).is_some());
        fs::remove_dir(dir.join("pictures")).unwrap();
        link(r"..\docs-other");
        assert!(dir.join(name).is_file());
        let direct = ImageStore::new();
        direct.set_document_dir(Some(dir));
        assert_eq!(
            direct.lookup(&image_widget(name, "")).error,
            Some(ImageError::OutsideDocument)
        );
        store
            .inner
            .borrow_mut()
            .background
            .as_mut()
            .unwrap()
            .checked
            .remove(name);
        let _ = store.request(name);
        refresh();
        assert!(store.request(name).is_none());
        assert_eq!(store.stats().decodes, 1);
        assert_eq!(store.cache_bytes(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_are_checked_against_the_real_folder_even_after_a_cache_hit() {
        use std::os::unix::fs::symlink;
        let root = scratch("doc-links");
        let dir = root.join("docs");
        let outside = root.join("docs-other");
        let alias = root.join("alias");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        symlink(&dir, &alias).unwrap();
        for folder in [&dir, &outside] {
            std::fs::write(folder.join("a.png"), encode_png(1, 1, &[1, 2, 3, 255])).unwrap();
        }
        let link = dir.join("source.png");
        symlink("a.png", &link).unwrap();
        let widget = image_widget("source.png", "one");
        let store = ImageStore::new();
        store.set_document_dir(Some(alias));
        assert!(store.lookup(&widget).image.is_some());
        assert!(store.lookup(&widget).image.is_some());
        std::fs::remove_file(&link).unwrap();
        symlink(outside.join("a.png"), &link).unwrap();
        assert_eq!(
            store.lookup(&widget).error,
            Some(ImageError::OutsideDocument)
        );
        symlink(&outside, dir.join("subdir")).unwrap();
        assert_eq!(
            store.lookup(&image_widget("subdir/a.png", "")).error,
            Some(ImageError::OutsideDocument)
        );
        assert_eq!(store.stats().decodes, 1);
    }

    #[test]
    fn a_relative_path_resolves_against_the_document_directory() {
        let dir = Path::new("docs").join("notes");
        assert_eq!(
            resolve_image_path(Some(&dir), "pics/a.png").unwrap(),
            dir.join("pics/a.png")
        );
        for relative in ["pics/./../a.png", "pics%2f%2e%2E%2fa.png", r"pics\..\a.png"] {
            assert_eq!(
                resolve_image_path(Some(&dir), relative).unwrap(),
                dir.join("a.png")
            );
        }
        assert_eq!(
            resolve_image_path(Some(&dir), "%252e%252e/a.png").unwrap(),
            dir.join("%2e%2e/a.png")
        );
        // No document directory: a relative path cannot resolve.
        assert_eq!(
            resolve_image_path(None, "a.png").unwrap_err(),
            ImageError::NoDocumentDirectory
        );
    }

    #[test]
    fn a_local_destination_cannot_leave_the_document_folder() {
        for destination in [
            "/pictures/a.png",
            r"\pics\a.png",
            "C:/pics/a.png",
            r"C:\pics\a.png",
            "%43%3A%5Cpics%5Ca.png",
            "%2Fpics/a.png",
            "~/a.png",
            "%7Euser/a.png",
            "../assets/a.png",
            "pics/../../a.png",
            r"pics\..\..\a.png",
            "..%2Fa.png",
            "%2e%2e%5ca.png",
            "pics/C:/a.png",
            "pics/%44%3a%5Ca.png",
        ] {
            assert!(
                resolve_image_path(Some(Path::new("docs")), destination).is_err(),
                "{destination}"
            );
            assert!(
                resolve_image_path(None, destination).is_err(),
                "{destination}"
            );
        }
    }

    #[test]
    fn remote_schemes_are_rejected() {
        let dir = Path::new("docs");
        for destination in [
            "http://example.com/a.png",
            "https://example.com/a.png",
            "data:image/png;base64,AAAA",
            "file:///C:/a.png",
            "FTP://example.com/a.png",
            "unknown://example.com/a.png",
        ] {
            let error = resolve_image_path(Some(dir), destination).unwrap_err();
            assert!(
                matches!(error, ImageError::RemoteScheme(_)),
                "{destination}: {error:?}"
            );
        }
        assert_eq!(
            resolve_image_path(Some(dir), "").unwrap_err(),
            ImageError::EmptyDestination
        );
    }

    #[test]
    fn schemes_and_drive_prefixes_cannot_be_file_names() {
        for name in [
            "notes:v2.png",
            "file.png:stream",
            "a:b.png",
            "https%3a//example.com/test.png",
            "sub/C:foo.png",
        ] {
            assert!(
                resolve_image_path(Some(Path::new("docs")), name).is_err(),
                "{name}"
            );
        }
    }

    #[test]
    fn network_and_device_paths_are_rejected() {
        for destination in [
            "\\\\server\\share\\a.png",
            "//server/share/a.png",
            "/\\server/share/a.png",
            "%5C/server/share/a.png",
            "%2F%5Cserver/share/a.png",
            "\\\\.\\pipe\\kern",
            "\\\\?\\UNC\\server\\share\\a.png",
        ] {
            assert_eq!(
                resolve_image_path(Some(Path::new("docs")), destination).unwrap_err(),
                ImageError::NetworkPath,
                "{destination}"
            );
        }
    }

    #[test]
    fn drive_relative_paths_are_rejected() {
        assert_eq!(
            resolve_image_path(Some(Path::new("docs")), "C:foo.png"),
            Err(ImageError::DriveRelative)
        );
    }

    #[test]
    fn percent_encoded_destinations_decode() {
        assert!(matches!(
            resolve_image_path(Some(Path::new("docs")), "a%00.png"),
            Err(ImageError::Unreadable(_))
        ));
        assert_eq!(percent_decode("my%20file.png"), "my file.png");
        // Invalid escapes stay literal.
        assert_eq!(percent_decode("100%.png"), "100%.png");
        assert_eq!(percent_decode("a%2"), "a%2");
        assert_eq!(percent_decode("%C3%A9.png"), "é.png");
        assert_eq!(
            resolve_image_path(Some(Path::new("docs")), "my%20file.png").unwrap(),
            Path::new("docs").join("my file.png")
        );
    }

    #[test]
    fn the_same_version_hits_the_cache_and_a_change_misses() {
        let path = scratch("cache-test.png");
        let rgba = [
            10u8, 20, 30, 255, 40, 50, 60, 255, 70, 80, 90, 255, 1, 2, 3, 255,
        ];
        std::fs::write(&path, encode_png(2, 2, &rgba)).expect("write png");
        let store = ImageStore::new();
        store.set_document_dir(path.parent().map(Path::to_path_buf));
        let widget = image_widget(path.file_name().unwrap().to_str().unwrap(), "cache");
        let first = store.lookup(&widget);
        assert!(first.image.is_some());
        assert_eq!(store.stats().decodes, 1);
        let second = store.lookup(&widget);
        assert!(second.image.is_some());
        assert_eq!(
            store.stats().hits,
            1,
            "same file identity: a hit, keys: {:?}",
            store.inner.borrow().order
        );
        assert_eq!(store.stats().decodes, 1);
        // A changed mtime is a different key: the next lookup decodes again.
        let file = std::fs::File::options()
            .write(true)
            .open(&path)
            .expect("open for mtime");
        file.set_modified(SystemTime::now() + std::time::Duration::from_secs(60))
            .expect("set mtime");
        let third = store.lookup(&widget);
        assert!(third.image.is_some());
        assert_eq!(store.stats().decodes, 2, "changed mtime misses");
    }

    /// A rewrite that keeps mtime and length is still a miss through the
    /// platform identity (inode+ctime).
    #[cfg(any(unix, windows))]
    #[test]
    fn a_rewritten_file_with_the_same_mtime_and_len_still_misses() {
        let path = scratch("identity-cache.png");
        let rgba = [7u8, 8, 9, 255].repeat(4);
        let valid = encode_png(2, 2, &rgba);
        // Same length, invalid content: the failure is cached under this key.
        let mut broken = valid.clone();
        for byte in &mut broken[valid.len() / 2..valid.len() / 2 + 4] {
            *byte ^= 0xFF;
        }
        std::fs::write(&path, &broken).expect("write broken");
        let store = ImageStore::new();
        store.set_document_dir(path.parent().map(Path::to_path_buf));
        let widget = image_widget(path.file_name().unwrap().to_str().unwrap(), "identity");
        let location =
            LocalImage::resolve(path.parent(), path.file_name().unwrap().to_str().unwrap())
                .unwrap();
        let key_before = location.open().expect("key").0;
        let first = store.lookup(&widget);
        assert!(first.image.is_none());
        let mtime = std::fs::metadata(&path).unwrap().modified().unwrap();
        // Filesystem timestamps come from a coarse clock (a few ms): let the
        // clock tick so the rewrite gets a different ctime.
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&path, &valid).expect("write fixed");
        let file = std::fs::File::options()
            .write(true)
            .open(&path)
            .expect("open");
        file.set_modified(mtime).expect("restore mtime");
        drop(file);
        // Same mtime and length, but a different platform change time.
        let key_after = location.open().expect("key").0;
        assert_ne!(key_before, key_after, "the rewrite is a different identity");
        let second = store.lookup(&widget);
        assert!(
            second.image.is_some(),
            "a repaired image decodes: {:?}",
            second.error
        );
    }

    #[test]
    fn a_broken_image_is_remembered_not_retried() {
        let path = scratch("broken-cache.png");
        std::fs::write(&path, b"not a png").expect("write");
        let store = ImageStore::new();
        store.set_document_dir(path.parent().map(Path::to_path_buf));
        let widget = image_widget(path.file_name().unwrap().to_str().unwrap(), "broken");
        let first = store.lookup(&widget);
        assert_eq!(first.error, Some(ImageError::UnsupportedFormat));
        assert_eq!(store.stats().failures, 1);
        let second = store.lookup(&widget);
        assert!(second.image.is_none());
        assert_eq!(store.stats().hits, 1, "the failure is cached");
        assert_eq!(store.stats().failures, 1);
    }

    #[test]
    fn a_column_change_reuses_the_decode() {
        let path = scratch("column-cache.png");
        let rgba: Vec<u8> = (0..40 * 20 * 4).map(|i| (i % 251) as u8).collect();
        std::fs::write(&path, encode_png(40, 20, &rgba)).expect("write");
        let store = ImageStore::new();
        store.set_document_dir(path.parent().map(Path::to_path_buf));
        store.set_max_width(100.0);
        let widget = image_widget(path.file_name().unwrap().to_str().unwrap(), "column");
        let image = store.lookup(&widget).image.expect("image");
        assert_eq!(store.display_size(&image), WidgetSize::new(40.0, 20.0));
        store.set_max_width(20.0);
        let narrow = store.lookup(&widget);
        assert_eq!(store.stats().decodes, 1, "the column is not a cache key");
        assert_eq!(
            store.display_size(&narrow.image.expect("image")),
            WidgetSize::new(20.0, 10.0)
        );
    }

    #[test]
    fn the_cache_is_byte_budgeted_and_lru() {
        // Many small images: more entries than the old 32-entry FIFO held,
        // all well under the byte budget, so a second pass is all hits.
        let dir = scratch("lru-images");
        std::fs::create_dir_all(&dir).expect("dir");
        let store = ImageStore::new();
        store.set_document_dir(Some(dir.clone()));
        let widgets: Vec<WidgetKind> = (0..40)
            .map(|i| image_widget(&format!("lru-{i}.png"), "lru"))
            .collect();
        let rgba = [3u8, 4, 5, 255].repeat(64);
        for widget in &widgets {
            let WidgetKind::Image { destination, .. } = widget else {
                panic!("image widget");
            };
            std::fs::write(dir.join(destination), encode_png(8, 8, &rgba)).expect("write");
        }
        for widget in &widgets {
            assert!(store.lookup(widget).image.is_some());
        }
        assert_eq!(store.stats().decodes, 40);
        for widget in &widgets {
            assert!(store.lookup(widget).image.is_some());
        }
        assert_eq!(store.stats().decodes, 40, "the second pass is all hits");
        assert_eq!(store.stats().hits, 40);
        assert!(store.cache_bytes() <= MAX_CACHE_BYTES);
    }

    #[test]
    fn failed_decodes_have_a_bounded_lru_even_when_the_pixel_cost_is_zero() {
        let store = ImageStore::new();
        let mut inner = store.inner.borrow_mut();
        let key = |idx: usize| CacheKey::File {
            path: PathBuf::from(format!("{idx}.png")),
            modified: None,
            len: 0,
            identity: (0, 0),
        };
        for i in 0..MAX_CACHE_ENTRIES {
            insert(&mut inner, key(i), None);
        }
        touch(&mut inner, &key(0));
        insert(&mut inner, key(MAX_CACHE_ENTRIES), None);
        assert_eq!(inner.cache.len(), MAX_CACHE_ENTRIES);
        assert_eq!(inner.order.len(), MAX_CACHE_ENTRIES);
        assert!(inner.cache.contains_key(&key(0)));
        assert!(!inner.cache.contains_key(&key(1)));
    }

    #[test]
    fn the_cache_evicts_by_bytes() {
        // One entry larger than half the budget: the second evicts the first.
        let dir = scratch("byte-images");
        std::fs::create_dir_all(&dir).expect("dir");
        let store = ImageStore::new();
        store.set_document_dir(Some(dir.clone()));
        // 4096x2048 RGBA = 32 MiB after the cap? Use a size whose RGBA is
        // large but still under the per-decode budget: 2048x2048 = 16 MiB.
        let side = 2048u32;
        let rgba = vec![9u8; side as usize * side as usize * 4];
        let bytes = encode_png(side, side, &rgba);
        let count = (MAX_CACHE_BYTES / (side as usize * side as usize * 4)) + 1;
        let widgets: Vec<WidgetKind> = (0..count)
            .map(|i| image_widget(&format!("big-{i}.png"), "big"))
            .collect();
        for widget in &widgets {
            let WidgetKind::Image { destination, .. } = widget else {
                panic!("image widget");
            };
            std::fs::write(dir.join(destination), &bytes).expect("write");
        }
        for widget in &widgets {
            assert!(store.lookup(widget).image.is_some());
        }
        assert!(store.stats().evictions > 0, "the byte budget evicted");
        assert!(store.cache_bytes() <= MAX_CACHE_BYTES);
    }

    #[test]
    fn a_wide_image_is_capped_but_not_column_scaled() {
        let width = MAX_IMAGE_DIMENSION + 100;
        let rgba: Vec<u8> = vec![128; width as usize * 2 * 4];
        let bytes = encode_png(width, 2, &rgba);
        let decoded = decode_png(Path::new("wide.png"), &bytes).expect("decode");
        assert_eq!(decoded.width, MAX_IMAGE_DIMENSION);
        assert_eq!(decoded.height, 2);
    }

    #[test]
    fn native_attachment_bounds_follow_dpi_location_and_orientation() {
        let local = Target::attachment(96, false);
        let web = Target::attachment(96, true);
        assert_eq!(local.size(3200, 1600, false), (760, 380));
        assert_eq!(web.size(3200, 1600, false), (560, 280));
        assert_eq!(web.size(1600, 3200, false), (210, 420));
        assert_eq!(local.size(3200, 1600, true), (420, 210));
        assert_eq!(
            Target::attachment(192, true).size(3200, 1600, false),
            (1120, 560)
        );
        assert_eq!(local.size(64, 32, false), (64, 32));
        for target in [local, web] {
            assert!(target.validate(8000, 5000, 123).is_ok());
            assert_eq!(target.validate(8000, 5001, 123), Err(ImageError::TooLarge));
            assert_eq!(target.validate(1, 12_001, 100), Err(ImageError::TooLarge));
            assert!(target.validate(12_000, 1, 100).is_ok());
        }
    }

    #[test]
    fn display_size_scales_down_to_the_column_only() {
        assert_eq!(display_size(8, 4, 200.0), (8, 4), "never upscaled");
        assert_eq!(display_size(40, 20, 20.0), (20, 10));
        assert_eq!(display_size(40, 20, 100.0), (40, 20));
        assert_eq!(display_size(1, 100, 10.0), (1, 100), "min 1 wide");
        // Degenerate inputs keep a drawable size.
        assert_eq!(display_size(0, 0, 10.0), (1, 1));
        assert_eq!(display_size(10, 10, f32::NAN), (10, 10));
    }

    #[test]
    fn refreshed_tracks_the_store_generation() {
        let store = ImageStore::new();
        let metrics = ImageMetrics::new(kern_layout::MockMetrics::monospace(), store.clone());
        let before = metrics.fingerprint();
        assert!(before.is_some());
        store.set_document_dir(Some(PathBuf::from("docs")));
        assert_eq!(
            metrics.fingerprint(),
            before,
            "the generation is frozen in the value"
        );
        let refreshed = metrics.refreshed().expect("refreshed");
        assert_ne!(
            refreshed.fingerprint(),
            before,
            "a refreshed value forces the re-measure"
        );
    }

    #[test]
    fn the_placeholder_text_is_bounded_and_never_empty() {
        assert_eq!(placeholder_text(&image_widget("a.png", "")), "[image]");
        assert_eq!(
            placeholder_text(&image_widget("a.png", "a photo")),
            "[image: a photo]"
        );
        let long = "x".repeat(200);
        let text = placeholder_text(&image_widget("a.png", &long));
        assert!(text.chars().count() <= PLACEHOLDER_ALT_MAX + "[image: ]".len());
        assert_eq!(
            placeholder_text(&image_widget("a.png", "first\nsecond")),
            "[image: first]"
        );
    }
}
