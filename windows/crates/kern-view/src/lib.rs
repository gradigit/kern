//! Headless editor view model for the Windows Kern editor.
//!
//! [`EditorState`] owns the document ([`BlockIndex`]),
//! its reveal-aware incremental layout ([`LayoutEngine`],
//! read through [`LayoutView`]), the caret and
//! selection, the scroll offset and the undo history, and executes
//! [`Command`]s: motions, selection extension, edits, undo/redo and scrolling.
//!
//! Everything here is UI-independent and deterministic, so the whole editing
//! semantics can be tested on any platform from scripted command traces
//! before a window exists. The Win32 shell only translates messages into
//! commands and paints the layout.
//!
//! # Coordinates
//!
//! Caret and selection offsets are **source bytes**, the display map's
//! coordinate system; edits convert to the char offsets the block index uses.
//!
//! # Reveal
//!
//! The interactive app uses rendered editing by default. Hybrid editing
//! shows local Markdown with [`Reveal::caret`]. Source view presents all
//! literal lines. Only hybrid editing changes the layout on caret motion.

#![forbid(unsafe_code)]

mod caret;
mod command;
mod find;
mod format;
mod history;
mod input;
mod line_edit;
mod paragraphs;
mod parallel;
mod state;

pub use caret::{Caret, Selection};
pub use command::{Command, Composition, CopyFlavor, EditOutcome, Motion};
pub use find::{
    find_matches, replace_all, replace_one, replace_one_in_buffer, FindQuery, FindState,
    ReplaceResult, Replacement, SearchDocument, DEFAULT_MATCH_CAP,
};
pub use format::InlineFormat;
pub use history::{AppliedEdit, History};
pub use input::{keymap, Key, KeyEvent, Modifiers};
pub use state::{
    link_url, CompositionPaint, EditorState, LineSelection, SearchSnapshot, SelectedRuns,
};

pub use kern_core::{Affinity, BlockIndex, LinkInfo, LinkTarget, Reveal};
pub use kern_layout::{
    CacheCounts, CachingMetrics, Layout, LayoutEngine, LayoutView, LineSegment, LineStop,
    LineStops, MockMetrics, Point, Rect, StopAffinity, TextMetrics, Viewport,
};
