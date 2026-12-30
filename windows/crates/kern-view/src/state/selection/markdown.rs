//! Markdown for a rendered selection. Only the two endpoint blocks can
//! have a delimiter outside the copied range. Preserve the original source
//! between them, including complete attachments and their original paths.
use super::{Command, EditorState, SelectedRuns, TextMetrics};
use kern_core::{BlockKind, InlineKind, InlineParse, LinkTarget, TextBuffer};
use std::borrow::Cow;
use std::ops::Range;

impl<M: TextMetrics + Clone> EditorState<M> {
    /// Reuse matching delimiters already at the destination. Only a
    /// rendered, single-line paste can borrow an inline style. Literal
    /// views and paragraph splits keep their ordinary paste behavior.
    pub fn markdown_paste(&self, text: &str) -> Option<Command> {
        if !self.rendered()
            || !text.starts_with(['*', '_', '~', '`', '['])
            || text.contains(['\r', '\n'])
        {
            return None;
        }
        let range = self.selection.range();
        if range.start == 0 && range.end == self.doc_end() {
            return None;
        }
        let pos = self.block_containing(range.start)?;
        let block = &self.index.blocks()[pos];
        let buffer = self.index.text_buffer();
        let bounds = buffer.char_to_byte(block.range.start)..buffer.char_to_byte(block.range.end);
        if range.start < bounds.start || range.end > bounds.end {
            return None;
        }
        let leaf = block.semantic_leaf();
        let code = matches!(leaf, BlockKind::FencedCode | BlockKind::IndentedCode);
        let heading = matches!(leaf, BlockKind::AtxHeading(_) | BlockKind::SetextHeading(_));
        let definitions = if self.definitions_valid {
            self.definitions.as_ref()
        } else {
            self.index.definitions()
        };
        let parsed = if code {
            Cow::Owned(InlineParse::default())
        } else if let Some(shared) = self.index.shared_inline_tree(pos, definitions) {
            Cow::Borrowed(shared)
        } else {
            Cow::Owned(self.index.parse_inline_tree_with(pos, definitions))
        };
        if !code && !heading && parsed.nodes.is_empty() {
            return None;
        }
        let fragment = kern_core::parse_inline_tree_in_block_with(text, 0, definitions);
        let mut part = 0..text.len();
        for node in &fragment.nodes {
            if node.range.start != part.start {
                break;
            }
            let kind = node.kind;
            let inner = node.body_range(&fragment.nodes)?;
            let whole = node.range == part;
            if whole
                && (code && kind == InlineKind::Code || heading && kind == InlineKind::Strong)
                && (range.start > bounds.start || range.is_empty())
            {
                part = inner;
                continue;
            }
            let Some(outer) = parsed.nodes.iter().find(|n| {
                n.kind == kind && n.range.start <= range.start && range.end <= n.range.end
            }) else {
                break;
            };
            let body = outer.body_range(&parsed.nodes)?;
            if kind == InlineKind::Link
                && whole
                && part.len() == text.len()
                && range.start <= body.start
                && range.end >= body.end
            {
                // Link labels cannot contain other links. A selected
                // link must acquire the target and title of its replacement.
                return Some(Command::ReplaceRange {
                    range: outer.range.clone(),
                    text: text.to_owned(),
                });
            }
            let style = matches!(
                kind,
                InlineKind::Strong | InlineKind::Strikethrough | InlineKind::Emphasis
            );
            if !style {
                match kind {
                    InlineKind::Code if !text[inner.clone()].contains('`') => {}
                    InlineKind::Link
                        if fragment
                            .links
                            .iter()
                            .find(|l| l.range == node.range)?
                            .target
                            == parsed.links.iter().find(|l| l.range == outer.range)?.target => {}
                    _ => break,
                }
            }
            if range.is_empty()
                && (range.start == outer.range.end || range.start == outer.range.start)
            {
                // At a shared boundary, join matching siblings. Back-to-back
                // markers such as **a****b** would otherwise become visible.
                if whole && part.len() == text.len() && style {
                    let at = if range.start == outer.range.end {
                        body.end
                    } else {
                        body.start
                    };
                    return Some(Command::ReplaceRange {
                        range: at..at,
                        text: text[inner].to_owned(),
                    });
                }
                break;
            }
            if !whole {
                // Two distinct runs can bookend the pasted fragment.
                // Borrow both markers only if the two inner pairs will
                // still match the host spelling.
                if !style {
                    break;
                }
                let last = fragment
                    .nodes
                    .iter()
                    .rev()
                    .find(|n| n.kind == kind && n.range.end == part.end)?;
                let final_body = last.body_range(&fragment.nodes)?;
                if buffer.slice_bytes(outer.range.start..body.start)?.as_str()
                    == &text[inner.end..node.range.end]
                    && buffer.slice_bytes(body.end..outer.range.end)?.as_str()
                        == &text[last.range.start..final_body.start]
                {
                    part = inner.start..final_body.end;
                }
                break;
            }
            part = inner;
        }
        (part.len() < text.len()).then(|| Command::InsertPaste(text[part].to_owned()))
    }
}

impl SelectedRuns<'_> {
    /// Compare with the source without allocating a second plain-text copy.
    pub fn matches_source(&self, text: &str) -> bool {
        self.range.len() == text.len()
            && self
                .index
                .text_buffer()
                .snapshot()
                .get_byte_slice(self.range())
                .is_some_and(|s| s == text)
    }

    /// Return the selected Markdown, balancing partially selected inline
    /// styles with their own delimiters. Only the paired delimiters and
    /// link targets can contribute bytes outside the selected range.
    pub fn markdown(&self) -> Option<String> {
        let mut fragment = Fragment {
            body: self.range(),
            open: Vec::new(),
            close: Vec::new(),
        };
        let buffer = self.index.text_buffer();
        if !self.index.is_source()
            && !self.blocks.is_empty()
            && self.range.len() != buffer.len_bytes()
        {
            let first = self.blocks.start;
            let last = self.blocks.end - 1;
            let definitions = self.definitions.unwrap_or_else(|| self.index.definitions());
            let mut parsed = None;
            for pos in [first, last] {
                let block = &self.index.blocks()[pos];
                if matches!(
                    block.semantic_leaf(),
                    BlockKind::FencedCode | BlockKind::IndentedCode | BlockKind::ThematicBreak
                ) {
                    continue;
                }
                let group = self.index.logical_blocks(pos);
                if parsed == Some(group.start) {
                    continue;
                }
                parsed = Some(group.start);
                let start = self.index.blocks()[group.start].range.start;
                let end = self.index.blocks()[group.end - 1].range.end;
                if self.range.start <= buffer.char_to_byte(start)
                    && self.range.end >= buffer.char_to_byte(end)
                {
                    continue;
                }
                if let Some(shared) = self.index.shared_inline_tree(pos, definitions) {
                    fragment.balance(shared, buffer)?;
                } else {
                    fragment
                        .balance(&self.index.parse_inline_tree_with(pos, definitions), buffer)?;
                }
            }
        }
        fragment.render(buffer)
    }
}

struct Marker {
    range: Range<usize>,
    text: String,
}

struct Fragment {
    body: Range<usize>,
    open: Vec<Marker>,
    close: Vec<Marker>,
}

impl Fragment {
    fn render(mut self, buffer: &TextBuffer) -> Option<String> {
        if self.body.is_empty() {
            return None;
        }
        if self.open.is_empty() && self.close.is_empty() {
            return buffer.slice_bytes(self.body);
        }
        // Equal positions must retain nesting order. A left endpoint
        // inside a link can also require changing its closing syntax.
        self.open.extend(self.close.into_iter().rev());
        self.open.sort_by_key(|change| change.range.start);
        let mut result = String::with_capacity(self.body.len() + 16);
        let mut at = self.body.start;
        for change in self.open {
            for chunk in buffer.chunks_in(at..change.range.start)? {
                result.push_str(chunk);
            }
            result.push_str(&change.text);
            at = change.range.end;
        }
        for chunk in buffer.chunks_in(at..self.body.end)? {
            result.push_str(chunk);
        }
        Some(result)
    }

    fn balance(&mut self, parse: &InlineParse, buffer: &TextBuffer) -> Option<()> {
        // A selection can begin or end inside hidden punctuation. Discard
        // those fragments when none of the node's body is selected.
        for node in parse.nodes.iter().rev() {
            let outer = &node.range;
            if outer.start >= self.body.end
                || outer.end <= self.body.start
                || node.kind == InlineKind::Image
            {
                continue;
            }
            if let Some(inner) = node.body_range(&parse.nodes) {
                if self.body.start >= inner.end {
                    self.body.start = outer.end;
                } else if self.body.end <= inner.start {
                    self.body.end = outer.start;
                }
            }
        }

        for node in &parse.nodes {
            let outer = &node.range;
            if outer.start >= self.body.end {
                break;
            }
            if outer.end <= self.body.start
                || node.kind == InlineKind::Image
                || (self.body.start <= outer.start && outer.end <= self.body.end)
            {
                continue;
            }
            let Some(inner) = node.body_range(&parse.nodes) else {
                continue;
            };
            let left = outer.start.max(self.body.start)..inner.start.max(self.body.start);
            let right = inner.end.min(self.body.end)..outer.end.min(self.body.end);
            let partial = self.body.start > inner.start || self.body.end < inner.end;
            let mut visible = left.end..right.start;
            let style = matches!(
                node.kind,
                InlineKind::Strong | InlineKind::Emphasis | InlineKind::Strikethrough
            );
            if partial && style {
                // Markdown emphasis must touch a non-space character.
                trim_style(buffer, &mut visible);
            }
            let link = if partial && matches!(node.kind, InlineKind::Autolink | InlineKind::Link) {
                parse.links.iter().find(|l| l.range == *outer)
            } else {
                None
            };
            let auto = node.kind == InlineKind::Autolink && partial;
            if auto || self.body.start > outer.start {
                let text = if auto {
                    "[".to_owned()
                } else if visible.is_empty() {
                    String::new()
                } else {
                    buffer.slice_bytes(outer.start..inner.start)?
                };
                self.open.push(Marker {
                    range: if left.is_empty() {
                        visible.start..visible.start
                    } else {
                        left
                    },
                    text,
                });
            }
            let replacement = if auto {
                let url = crate::link_url(link?);
                let scheme = if url.contains('@') && !url.contains(':') {
                    "mailto:"
                } else {
                    ""
                };
                Some(format!("](<{scheme}{}>)", url.replace('\\', "\\\\")))
            } else if let Some(info) = link {
                // Keep the original reference identity when the selected
                // label changes the implicit lookup in [name] or [name][].
                if matches!(info.target, LinkTarget::Reference { .. })
                    && matches!(outer.end - info.label.end, 1 | 3)
                {
                    Some(format!("][{}]", buffer.slice_bytes(info.label.clone())?))
                } else {
                    None
                }
            } else {
                None
            };
            if replacement.is_some() || self.body.end < outer.end {
                let text = match replacement {
                    Some(explicit) => explicit,
                    None if visible.is_empty() => String::new(),
                    None => buffer.slice_bytes(inner.end..outer.end)?,
                };
                self.close.push(Marker {
                    range: if right.is_empty() {
                        visible.end..visible.end
                    } else {
                        right
                    },
                    text,
                });
            }
        }
        Some(())
    }
}

fn trim_style(buffer: &TextBuffer, text: &mut Range<usize>) {
    for ch in buffer.chars_from_byte(text.start, true) {
        if text.start >= text.end || !ch.is_whitespace() {
            break;
        }
        text.start += ch.len_utf8();
    }
    for ch in buffer.chars_from_byte(text.end, false) {
        if text.start >= text.end || !ch.is_whitespace() {
            break;
        }
        text.end -= ch.len_utf8();
    }
}
