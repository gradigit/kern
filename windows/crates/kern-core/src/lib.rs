//! Portable core for the Windows Kern editor.
//!
//! This crate is UI-independent: it holds the rope-backed text buffer, the
//! baseline Markdown parser wrapper and the incremental block index, the
//! inline parse tree, and the decoration model. Later Windows units build the
//! DirectWrite/Direct2D layers on top of it.

#![forbid(unsafe_code)]

pub mod block_index;
pub mod buffer;
pub mod cache;
pub mod decoration;
pub mod definitions;
pub mod display;
pub mod export;
pub mod inline;
pub mod math;
pub mod mermaid;
pub mod parser;
pub mod rng;

pub use block_index::{
    table_pipes, Block, BlockIndex, BlockKind, Container, ContainerKind, DocumentOptions, Edit,
};
pub use buffer::TextBuffer;
pub use cache::{InlineCache, INLINE_PARSER_VERSION};
pub use decoration::{
    decorate, decorate_block, decorate_block_cached, decorate_block_with_definitions,
    decorate_block_with_source, decorate_block_with_source_into, decorate_into, BlockMarkerRole,
    CalloutKind, DecorationPiece, PieceKind, Reveal, StyleSet, WidgetKind,
};
pub use definitions::{normalize_label, Definition, DefinitionMap};
pub use display::{Affinity, DisplayEntry, DisplayKind, DisplayLine, DisplayMap, LineBreak};
pub use export::{export_markdown, ExportOptions, ExportStyle};
pub use inline::{
    parse_inline_tree, parse_inline_tree_in_block, parse_inline_tree_in_block_with,
    parse_inline_tree_with, parse_inlines, parse_inlines_in_block, parse_inlines_in_block_with,
    parse_inlines_with, InlineKind, InlineNode, InlineParse, InlineSpan, LinkInfo, LinkTarget,
};
pub use math::{normalize_latex, MAX_MATH_SOURCE};
pub use mermaid::{
    parse as parse_mermaid, Diagram, DiagramEdge, DiagramNode, Direction as MermaidDirection,
    EdgeStyle as MermaidEdgeStyle, MermaidError, NodeShape as MermaidNodeShape, MAX_DIAGRAM_EDGES,
    MAX_DIAGRAM_NODES, MAX_LABEL_CHARS as MAX_MERMAID_LABEL_CHARS, MAX_MERMAID_SOURCE,
};
pub use parser::{count_events, parse_markdown, parse_with_offsets};
