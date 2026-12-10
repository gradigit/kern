//! The Windows application layer for the Kern editor.
//!
//! Two layers, split so most of the app is testable on any host:
//!
//! - [`app`] and [`paint`] are platform-neutral: [`App`] turns input
//!   [`Event`]s into [`Effect`]s and renders a [`PaintPlan`], and the
//!   [`Painter`] trait abstracts the drawing backend.
//! - [`gdi`] and [`win32`] (Windows only) are the thin host: a window, the
//!   message loop, GDI text metrics and double-buffered painting.
//!
//! The split is the point: everything that can be validated headlessly lives
//! outside the `cfg(windows)` modules.

#![warn(missing_docs)]

pub mod app;
pub mod encoding;
pub mod file;
pub mod ime;
pub mod paint;

#[cfg(windows)]
pub mod gdi;
#[cfg(windows)]
pub mod win32;

pub use app::{
    shell_shortcut, App, CloseChoice, CompositionEvent, Discard, Effect, Event, FindBar, FindField,
    MouseEvent, MouseKind, ScrollBarEvent, ScrollMetrics, ShellAction,
};
pub use encoding::{
    decode, decode_file, detect_line_ending, encode, encode_with_encoding, DecodedFile, Encoding,
    FileMeta, LineEnding,
};
pub use file::{write_atomic, write_atomic_bytes};
pub use ime::{ImeMessage, ImeState, ImeTransition};
pub use paint::{
    Color, FindStrip, HitSpan, LinePaint, PaintPlan, Painter, SelectionSpan, Style, TextRun,
};

/// The text metrics the app measures with on this platform.
///
/// On Windows the GDI metrics is wrapped in [`CachingMetrics`]: shaped runs and
/// per-char advances are memoized across caret queries and repaints. A DPI
/// change replaces the font, and with it the wrapped metrics and its cache.
///
/// [`CachingMetrics`]: kern_view::CachingMetrics
#[cfg(windows)]
pub type PlatformMetrics = kern_view::CachingMetrics<gdi::GdiMetrics>;

/// The text metrics the app measures with on this platform.
#[cfg(not(windows))]
pub type PlatformMetrics = kern_view::MockMetrics;
