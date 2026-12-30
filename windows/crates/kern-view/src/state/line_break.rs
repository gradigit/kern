//! A single rendered line separator (Shift+Enter). Keep list bodies
//! inside the same item and table cells inside the same physical row.
use super::*;
use kern_core::ContainerKind;

impl<M: TextMetrics + Clone> EditorState<M> {
    pub(super) fn line_break(&mut self, outcome: &mut EditOutcome) {
        if !self.rendered() || !self.metrics().document_layout() {
            self.insert_paste("\n", outcome);
            return;
        }
        let mut range = self.selection.range();
        if range.is_empty() {
            let at = self.after_prefix(range.start);
            range = at..at;
        }
        let block = self.block_containing(range.start);
        let text = self.break_text(block, range.start);
        let carry = if range.is_empty() {
            self.styles_after_break(block, range.start)
        } else {
            typing::Typing::default()
        };
        self.typing.clear();
        if text == "<br>" {
            self.insert_cell_break(range, outcome);
        } else {
            self.replace_visible(range, &text, GroupKind::None, outcome);
        }
        if outcome.document_changed {
            self.typing = carry;
        }
    }

    /// Remove the generated continuation padding with the line separator.
    /// Only match the exact prefix of this paragraph, and leave extra
    /// whitespace, a following paragraph and a fresh list marker alone.
    pub(super) fn join_continuation(
        &self,
        unit: &Range<usize>,
        forward: bool,
    ) -> Option<Range<usize>> {
        let buffer = self.index.text_buffer();
        let offset = self.caret.offset;
        let next = if forward {
            if !matches!(self.char_at(unit.end), Some(' ' | '>')) {
                return None;
            }
            unit.end
        } else {
            if !matches!(self.char_at(unit.start), Some(' ' | '>')) {
                return None;
            }
            buffer.char_to_byte(
                buffer.line_to_char(buffer.char_to_line(buffer.byte_to_char(offset)))?,
            )
        };
        let lf = next.checked_sub(1)?;
        if self.char_at(lf) != Some('\n') {
            return None;
        }
        let owner = self.block_containing(lf)?;
        if self.index.blocks()[owner].semantic_leaf() != BlockKind::Paragraph {
            return None;
        }
        let layout = self.layout();
        let map = layout.block_display_map(owner)?;
        let entry = &map.entries()[map.entry_at_source(lf)?];
        let start = map.block().start + entry.source.start;
        if !matches!(
            entry.kind,
            DisplayKind::LineBreak | DisplayKind::MarkdownBreak { cell: false }
        ) || (forward && unit.start != start)
        {
            return None;
        }
        let spelling = self.break_text(Some(owner), start);
        let (marker, indent) = spelling.split_once('\n')?;
        if indent.is_empty() || marker.is_empty() != matches!(entry.kind, DisplayKind::LineBreak) {
            return None;
        }
        let end = next + indent.len();
        if (!forward && offset != end)
            || end > buffer.len_bytes()
            || !buffer
                .chars_from_byte(next, true)
                .take(indent.len())
                .eq(indent.chars())
        {
            return None;
        }
        // A prefix on another block can belong to a new list, quote
        // or code fence. The empty continuation after Shift+Enter is
        // still a gap in the block index until it gains its first glyph.
        if end > map.block().end && !matches!(self.char_at(end), None | Some('\n' | '\r')) {
            return None;
        }
        Some(start..end)
    }

    fn break_text(&self, block: Option<usize>, at: usize) -> String {
        let mut prefix = String::new();
        let mut list = false;
        if let Some(i) = block {
            let b = &self.index.blocks()[i];
            match b.semantic_leaf() {
                BlockKind::Table => return "<br>".into(),
                BlockKind::IndentedCode
                | BlockKind::FencedCode
                | BlockKind::HtmlBlock
                | BlockKind::ReferenceDefinition => return "\n".into(),
                _ => {}
            }
            for c in b.container_path() {
                let end = prefix.len() + usize::from(c.width);
                if c.kind == ContainerKind::BlockQuote {
                    prefix.extend(std::iter::repeat(' ').take(usize::from(c.leading)));
                    prefix.push('>');
                } else {
                    list = true;
                }
                prefix.extend(std::iter::repeat(' ').take(end - prefix.len()));
            }
            if !list && b.semantic_leaf() == BlockKind::Paragraph {
                // A standalone task has no list container. Check the live
                // decoration, since a reference or code span may look like one.
                let layout = self.layout();
                if let Some(map) = layout.block_display_map(i) {
                    let base = map.block().start;
                    if let Some(task) = crate::line_edit::previous_task(&map, at) {
                        let indent = map.source_text()[..task - base]
                            .rsplit('\n')
                            .next()
                            .unwrap_or("")
                            .len();
                        prefix.extend(
                            std::iter::repeat(' ').take(indent.saturating_sub(prefix.len()) + 2),
                        );
                        list = true;
                    }
                }
            }
        }
        let mut text = String::with_capacity(prefix.len() + 3);
        if !list {
            // Escape a literal backslash at the caret before adding the
            // Markdown hard break. Already escaped pairs need no change.
            if self
                .index
                .text_buffer()
                .chars_from_byte(at, false)
                .take_while(|&c| c == '\\')
                .count()
                % 2
                == 1
            {
                text.push('\\');
            }
            text.push('\\');
        }
        text.push('\n');
        text.push_str(&prefix);
        text
    }
}
