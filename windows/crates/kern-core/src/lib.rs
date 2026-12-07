//! Portable core for the Windows Kern editor.
//!
//! This crate is UI-independent: it holds the rope-backed text buffer, the
//! baseline Markdown parser wrapper and the incremental block index. Later
//! Windows units build the DirectWrite/Direct2D layers on top of it.

#![forbid(unsafe_code)]

pub mod block_index;
pub mod buffer;
pub mod inline;
pub mod parser;
pub mod rng;

pub use block_index::{Block, BlockIndex, BlockKind, Container, ContainerKind};
pub use buffer::TextBuffer;
pub use inline::{parse_inlines, parse_inlines_in_block, InlineKind, InlineSpan};
pub use parser::{count_events, parse_markdown, parse_with_offsets};
