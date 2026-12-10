//! Headless line layout over the display map.
//!
//! [`Layout`] turns a [`BlockIndex`](kern_core::BlockIndex) into visual lines:
//! for every block it builds the [`DisplayMap`](kern_core::DisplayMap), wraps
//! each display line to a pixel width with [`TextMetrics`], and keeps a
//! [`HeightSummary`] so scroll offsets map to lines in O(log n). Hit testing
//! ([`Layout::caret_rect`], [`Layout::offset_at_point`]) goes through the same
//! data, so a point and a caret agree exactly.
//!
//! # Coordinates
//!
//! - **Source**: absolute UTF-8 bytes, as in `kern-core`.
//! - **Display**: absolute UTF-16 code units, chained across blocks by the
//!   `display_base` a [`DisplayMap`](kern_core::DisplayMap) is built at.
//! - **Layout**: pixels from the top-left of the document, `y` growing
//!   downwards. Every line box starts at `x = 0` until block indentation is
//!   modelled.
//!
//! # Invariants
//!
//! 1. For every block the line boxes' `source` ranges tile the block source
//!    range exactly, in order, and their `display` ranges tile the block
//!    display range exactly, in order.
//! 2. Every `DisplayLine` - visible or hidden break - produces at least one
//!    visual line, and no visual line crosses a display line.
//! 3. `content_source`/`content_display` are the line without its break; only
//!    the last visual line of a display line owns the break.
//! 4. A line's `width` is the sum of the advances of its content atoms. A
//!    trailing whitespace run may hang past the wrap width.
//! 5. `y` is the prefix sum of the heights before the line; the height
//!    summary and the line boxes always agree.
//!
//! # Not here (M0)
//!
//! No incremental layout cache, no block indentation, no per-style line
//! heights, no rendering. Reveal-aware layout exists as a build entry point
//! ([`Layout::build_with_reveal`], [`Layout::build_with_metrics_and_reveal`]);
//! the reveal policy (which caret reveals what) is the view's job.

#![forbid(unsafe_code)]

mod engine;
mod geometry;
mod hit;
mod layout;
mod metrics;
// Test-support replay of shaped metrics; never compiled into the library.
#[cfg(test)]
mod replay;
mod summary;

pub use engine::{
    definitions_map_stamp, definitions_stamp, AnchorPosition, BlockMap, LayoutAnchor, LayoutEngine,
    LayoutView, SyncStats,
};
pub use geometry::{Point, Rect};
pub use layout::{BlockLayout, Layout, LineBox, Viewport};
pub use metrics::{
    Cluster, CountingMetrics, MockFlavor, MockMetrics, ShapedRun, TextMetrics, WorkCounts,
};
pub use summary::HeightSummary;
