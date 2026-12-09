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
pub mod file;
pub mod paint;

#[cfg(windows)]
pub mod gdi;
#[cfg(windows)]
pub mod win32;

pub use app::{
    shell_shortcut, App, CloseChoice, Discard, Effect, Event, MouseEvent, MouseKind,
    ScrollBarEvent, ScrollMetrics, ShellAction,
};
pub use file::write_atomic;
pub use paint::{Color, LinePaint, PaintPlan, Painter, SelectionSpan, Style, TextRun};

/// The text metrics the app measures with on this platform.
#[cfg(windows)]
pub type PlatformMetrics = gdi::GdiMetrics;

/// The text metrics the app measures with on this platform.
#[cfg(not(windows))]
pub type PlatformMetrics = kern_view::MockMetrics;
