//! Markdown formatting edits. Delimiter removal uses the parsed inline tree
//! so escaped punctuation and unmatched markers remain literal.

use std::ops::Range;

use crate::{Caret, Selection};
use kern_core::{BlockIndex, InlineKind};

mod selection;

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
        literal: bool,
    ) -> Option<FormatEdit> {
        if !selection.is_collapsed() {
            return selection::edit(
                self,
                index,
                block?,
                selection,
                selection.range(),
                definitions,
                literal,
            );
        }
        let (marker, kind) = self.marker();
        let range = selection.range();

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
                let Some(content) = node.body_range(&parsed.nodes) else {
                    continue;
                };
                if !(content.start..=content.end).contains(&range.start) {
                    continue;
                }
                // Turning off an existing wrapper at the caret has the same
                // Markdown constraints as selecting its body. Keep the caret
                // collapsed and map its position through any required escapes.
                return selection::edit(
                    self,
                    index,
                    block,
                    selection,
                    content,
                    definitions,
                    literal,
                );
            }
        }
        let at = range.start + marker.len();
        Some(FormatEdit {
            range,
            replacement: marker.repeat(2),
            selection: Selection::caret(Caret::before(at)),
        })
    }
}
