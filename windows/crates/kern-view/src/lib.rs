//! Headless editor view model for the Windows Kern editor.
//!
//! [`EditorState`] owns the document ([`BlockIndex`](kern_core::BlockIndex)),
//! its reveal-aware [`Layout`](kern_layout::Layout), the caret and selection,
//! the scroll offset and the undo history, and executes [`Command`]s:
//! motions, selection extension, edits, undo/redo and scrolling.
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
//! The layout is rebuilt with [`Reveal::caret`](kern_core::Reveal::caret) at
//! the caret, so the Markdown markers on the caret's line render as text and
//! their height is accounted for. A command that does not change the caret
//! offset or the document does no layout work; any caret offset change or edit
//! rebuilds the whole layout (incremental layout is a later unit).

#![forbid(unsafe_code)]

mod caret;
mod command;
mod history;
mod state;

pub use caret::{Caret, Selection};
pub use command::{Command, Composition, CopyFlavor, EditOutcome, Motion};
pub use history::{AppliedEdit, History};
pub use state::EditorState;

pub use kern_core::{Affinity, BlockIndex, Reveal};
pub use kern_layout::{Layout, MockMetrics, Point, Rect, TextMetrics, Viewport};
