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
//!   downwards. Every line box starts at `x = inset` (0 without a content
//!   inset) and wraps at `content_width(width, inset)`; the inset centers a
//!   readable column without changing the document's coordinate space.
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
//! 4. A prose line's `width` is the sum of its content advances. Trailing
//!    whitespace can hang past the wrap width. A table row can contain
//!    independently wrapped [cell lines](CellLine) within the grid width.
//! 5. `y` is the prefix sum of the heights before the line; the height
//!    summary and the line boxes always agree.
//!
//! # Not here (M0)
//!
//! No incremental layout cache, no block indentation, no per-style line
//! heights, no rendering. Reveal-aware layout exists as a build entry point
//! ([`Layout::build_with_reveal`], [`Layout::build_with_metrics_and_reveal`]);
//! the reveal policy (which caret reveals what) is the view's job.
//!
//! # Test-support replay
//!
//! The `testkit` feature (off by default) exposes `ReplayMetrics`,
//! `ShapedMockMetrics` and the JSON `MetricsFixture` so a consumer's test
//! harness can replay a recorded shaping run; this crate's own tests get the
//! same module through `cfg(test)`. It never reaches a default build.

#![forbid(unsafe_code)]

mod bidi;
mod engine;
mod fallback;
mod geometry;
mod hit;
mod layout;
mod math;
pub use math::{FormulaGeometry, FormulaLine};
mod mermaid;
mod metrics;
mod table;
// Test-support replay of shaped metrics: compiled for this crate's own tests
// and (through the `testkit` feature) for test harnesses of consumers; never
// part of a default library build.
#[cfg(any(test, feature = "testkit"))]
mod replay;
mod stops;
mod summary;
mod utf16;

pub use engine::{
    definitions_map_stamp, definitions_stamp, AnchorPosition, BlockMap, EditorLayout, LayoutAnchor,
    LayoutEngine, LayoutView, SyncStats,
};
pub use fallback::{FallbackMetrics, Family, FamilyTable};
pub use geometry::{Point, Rect};
pub use layout::{
    centered_inset, content_width, text_advance, BlockLayout, Layout, LineBox, Viewport,
};
pub use mermaid::{
    layout_diagram, layout_text_diagram, DiagramLayout, LabelLine, LaidOutEdge, LaidOutNode,
    MAX_DIAGRAM_HEIGHT, MAX_DIAGRAM_WIDTH,
};
pub use metrics::{
    CacheCounts, CachingMetrics, Cluster, CountingMetrics, MockFlavor, MockMetrics, ShapeStyle,
    ShapedRun, TextMetrics, WidgetSize, WorkCounts,
};
#[cfg(feature = "testkit")]
pub use replay::{
    FixtureCluster, FixtureFont, FixtureStyle, MetricsFixture, ReplayError, ReplayMetrics,
    ShapedEntry, ShapedMockMetrics, Utf16MetricsFixture,
};
pub use stops::{LineSegment, LineStop, LineStops, StopAffinity};
pub use summary::HeightSummary;
pub use table::cells::CellLine;
pub use table::overflow::TableViewport;
pub use utf16::{clusters_from_utf16, clusters_from_utf16_with, ClusterError, Utf16Cluster};
