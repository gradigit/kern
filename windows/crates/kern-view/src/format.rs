//! Markdown formatting edits. Delimiter removal uses the parsed inline tree
//! so escaped punctuation and unmatched markers remain literal.

use std::ops::Range;

use crate::{Caret, Selection};
use kern_core::{BlockIndex, InlineKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InlineFormat {
    Bold,
    Italic,
    Strike,
    Code,
}

pub(crate) struct FormatEdit {
    pub range: Range<usize>,
    pub replacement: String,
    pub selection: Selection,
}

fn oriented(range: Range<usize>, backwards: bool) -> Selection {
    let (start, end) = (Caret::before(range.start), Caret::before(range.end));
    if backwards {
        Selection::new(end, start)
    } else {
        Selection::new(start, end)
    }
}

impl InlineFormat {
    pub(crate) fn marker(self) -> (&'static str, InlineKind) {
        match self {
            Self::Bold => ("**", InlineKind::Strong),
            Self::Italic => ("*", InlineKind::Emphasis),
            Self::Strike => ("~~", InlineKind::Strikethrough),
            Self::Code => ("`", InlineKind::Code),
        }
    }

    pub(crate) fn edit(
        self,
        index: &BlockIndex,
        block: Option<usize>,
        selection: Selection,
        definitions: &kern_core::DefinitionMap,
    ) -> Option<FormatEdit> {
        let (marker, kind) = self.marker();
        let buffer = index.text_buffer();
        let backwards = selection.anchor.offset > selection.head.offset;
        let mut range = selection.range();
        let selected = buffer.slice_bytes(range.clone())?;
        let body = selected.trim();
        if !range.is_empty() && body.is_empty() {
            return None;
        }
        range.start += selected.len() - selected.trim_start().len();
        range.end = range.start + body.len();
        // Inline delimiters cannot span paragraph boundaries.
        if body.contains('\n') || body.contains('\r') {
            return None;
        }

        if let Some(block) = block {
            let parsed = index.parse_inline_tree_with(block, definitions);
            for node in parsed.nodes.iter().rev() {
                if node.range.start > range.start || node.range.end < range.end {
                    continue;
                }
                if node.kind == InlineKind::Code && kind != node.kind {
                    return None;
                }
                if node.kind != kind {
                    continue;
                }
                let source = buffer.slice_bytes(node.range.clone())?;
                let delimiter = match self {
                    Self::Code => source.len() - source.trim_start_matches('`').len(),
                    Self::Strike if !source.starts_with("~~") => 1,
                    _ => marker.len(),
                };
                if delimiter == 0 || delimiter * 2 > source.len() {
                    continue;
                }
                let mut inner = &source[delimiter..source.len() - delimiter];
                let mut prefix = delimiter;
                if self == Self::Code
                    && inner.starts_with(' ')
                    && inner.ends_with(' ')
                    && !inner.trim().is_empty()
                {
                    inner = &inner[1..inner.len() - 1];
                    prefix += 1;
                }
                let start = node.range.start;
                let content = start + prefix..start + prefix + inner.len();
                let after = if range == node.range || range == content {
                    start..start + inner.len()
                } else if range.is_empty() && (content.start..=content.end).contains(&range.start) {
                    let at = range.start - prefix;
                    at..at
                } else {
                    continue;
                };
                return Some(FormatEdit {
                    range: node.range.clone(),
                    replacement: inner.to_owned(),
                    selection: oriented(after, backwards),
                });
            }
        }
        let (open, close) = if self == Self::Code {
            // A longer fence keeps literal backticks in the selected text.
            let longest = body.split(|c| c != '`').map(str::len).max().unwrap_or(0);
            let fence = "`".repeat(longest + 1);
            if body.starts_with('`') || body.ends_with('`') {
                (format!("{fence} "), format!(" {fence}"))
            } else {
                (fence.clone(), fence)
            }
        } else {
            (marker.to_owned(), marker.to_owned())
        };
        let start = range.start + open.len();
        Some(FormatEdit {
            range,
            replacement: format!("{open}{body}{close}"),
            selection: oriented(start..start + body.len(), backwards),
        })
    }
}
