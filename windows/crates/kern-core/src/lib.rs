//! Portable core for the Windows Kern editor.
//!
//! This crate is UI-independent: it holds the rope-backed text buffer and the
//! baseline Markdown parser wrapper. Later Windows units build the
//! DirectWrite/Direct2D layers on top of it.

#![forbid(unsafe_code)]

pub mod buffer;
pub mod parser;
pub mod rng;

pub use buffer::TextBuffer;
pub use parser::{count_events, parse_markdown, parse_with_offsets};
