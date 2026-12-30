//! The Windows application layer for the Kern editor.
//!
//! Two layers, split so most of the app is testable on any host:
//!
//! - [`app`] and [`paint`] are platform-neutral: [`App`] turns input
//!   [`Event`]s into [`Effect`]s and renders a [`PaintPlan`], and the
//!   [`Painter`] trait abstracts the drawing backend.
//! - [`gdi`] and [`win32`] (Windows only) are the thin host: a window, the
//!   message loop, GDI text metrics and double-buffered painting;
//!   [`dwrite_com`] adds DirectWrite shaping and text painting on top, with
//!   the GDI path as its fallback.
//!
//! The split is the point: everything that can be validated headlessly lives
//! outside the `cfg(windows)` modules.

#![warn(missing_docs)]

pub mod a11y;
pub mod app;
mod clipboard;
pub mod commands;
pub mod config;
pub mod desktop;
mod document_path;
pub mod dwrite;
pub mod encoding;
pub mod file;
pub mod image;
pub mod ime;
pub mod latency;
#[cfg(any(windows, test))]
mod menu;
pub mod metrics;
pub mod outline;
pub mod overlay;
pub mod paint;
pub mod panic_hook;
pub mod settings_sheet;
pub mod status;
mod syntax;
#[cfg(test)]
#[path = "../tests/common/dirs.rs"]
mod test_dirs;
pub mod text_backend;
pub mod theme;

#[cfg(windows)]
pub mod dwrite_com;
#[cfg(windows)]
pub mod gdi;
#[cfg(all(windows, feature = "uia"))]
pub mod uia;
#[cfg(windows)]
pub mod win32;

pub use a11y::{
    A11yChanges, A11ySnapshot, A11yTracker, DocumentElement, RangeEndpoint, TextSpan, TextUnitKind,
    DOCUMENT_CONTROL_TYPE, DOCUMENT_NAME,
};
pub use app::{
    link_click_opens, link_policy, link_scheme, link_scheme_allowed, open_url_for, shell_shortcut,
    AccessibleAction, App, CodeTarget, CompositionEvent, ConfirmChoice, CutTarget, Discard,
    DocumentLink, Effect, Event, ExportStyle, FindBar, FindField, LinkChange, LinkDraft,
    LinkPolicy, MarkdownExport, MouseEvent, MouseKind, PickerPage, ScrollBarEvent, ScrollMetrics,
    ShellAction, ALLOWED_LINK_SCHEMES,
};
pub use commands::{available, command_for, Action, Command, CommandContext, COMMANDS};
pub use config::{
    config_path, config_path_for, recent_key, CheckboxHitTarget, Config, ConfigWarning,
    ExportDialect, ExtensionExport, FontDesign, LoadedConfig, MermaidMode, OfficialMermaid,
    OrderedNumbering, Platform, TaskRendering, CONFIG_DIR_NAME, CONFIG_DIR_NAME_WINDOWS,
    CONFIG_FILE_NAME, CONFIG_VERSION, DEFAULT_FONT_SIZE, DEFAULT_TAB_WIDTH, MAX_FONT_SIZE,
    MAX_RECENT_FILES, MAX_TAB_WIDTH, MIN_FONT_SIZE, MIN_TAB_WIDTH,
};
pub use encoding::{
    decode, decode_file, decode_file_owned, detect_line_ending, encode, encode_with_encoding,
    DecodedFile, Encoding, FileMeta, LineEnding,
};
pub use file::{write_atomic, write_atomic_bytes};
pub use image::{
    decode_png, is_png, placeholder_text, resolve_image_path, DecodedImage, ImageError,
    ImageLookup, ImageMetrics, ImageStats, ImageStore, DEFAULT_MAX_IMAGE_WIDTH,
    MAX_IMAGE_DIMENSION,
};
pub use ime::{ImeMessage, ImeState, ImeTransition};
pub use latency::{
    setup, setup_from_env, LatencyLog, LatencySetup, Phase, DEFAULT_SIZE_CAP, LATENCY_CAP_MARKER,
    LATENCY_COLUMNS, LATENCY_HEADER, LATENCY_LOG_ENV, LATENCY_NESTING_NOTE,
};
pub use metrics::{ConfigMetrics, TabbedMetrics};
pub use outline::{outline_items, outline_rows, OutlineItem, EMPTY_HEADING};
pub use overlay::{ListItem, ListOverlay};
pub use paint::{
    BlockPaint, Color, DiagramEdgePaint, DiagramLabelPaint, DiagramNodePaint, DiagramPaint,
    DiagramShape, FindStrip, HitSpan, LinePaint, OverlayPaint, OverlayRowPaint, PaintPlan, Painter,
    SelectionSpan, SheetPaint, SheetRowPaint, StatusPaint, Style, TextRun,
};
pub use panic_hook::{
    append_panic_record, format_panic_record, install_panic_hook, panic_identity, panic_log_path,
    panic_log_path_for, PANIC_DIR_NAME, PANIC_DIR_NAME_WINDOWS, PANIC_LOG_ENV, PANIC_LOG_FILE_NAME,
};
pub use settings_sheet::{SettingsRow, SettingsSheet};
pub use status::{caret_line_column, elide_middle, range_chars, StatusInfo, STATUS_PATH_BUDGET};
pub use theme::{CustomTheme, DocumentColors, Palette, Role, ThemeChoice};

/// The text metrics the app measures with on this platform.
///
/// On Windows the DirectWrite backend (with GDI fallback) is wrapped in
/// [`CachingMetrics`] (shaped runs and per-char advances are memoized across
/// caret queries and repaints), in [`TabbedMetrics`] (tab stops from the
/// config) and in [`ImageMetrics`] (image widgets sized from the shared
/// [`ImageStore`]). A DPI change replaces the font, and with it the wrapped
/// metrics and its cache.
///
/// [`CachingMetrics`]: kern_view::CachingMetrics
#[cfg(windows)]
pub type PlatformMetrics = image::ImageMetrics<
    metrics::TabbedMetrics<kern_view::CachingMetrics<dwrite_com::FallbackMetrics>>,
>;

/// The text metrics the app measures with on this platform.
#[cfg(not(windows))]
pub type PlatformMetrics = kern_view::MockMetrics;
