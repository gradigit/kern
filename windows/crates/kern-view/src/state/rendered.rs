//! Edits in the rendered view use the current display map to find visible
//! characters. For edits crossing inline syntax, only the endpoint blocks
//! can have a delimiter whose partner is outside the edit. Keep or move
//! those delimiters in the same history record as the user's change.
use super::*;
use kern_core::{BlockMarkerRole as Role, InlineKind, InlineNode};
use std::borrow::Cow;

fn prefix(role: Role) -> bool {
    matches!(
        role,
        Role::HeadingHash
            | Role::ListMarker
            | Role::QuoteMarker
            | Role::Callout(_)
            | Role::TaskBox { .. }
    )
}

/// The span between a node's opening and closing syntax. A parent's own
/// text events need not include its nested constructs.
fn body(node: &InlineNode, nodes: &[InlineNode]) -> Option<Range<usize>> {
    let mut start = node.range.end;
    let mut end = node.range.start;
    for part in node
        .content
        .iter()
        .chain(node.children.iter().map(|&i| &nodes[i].range))
    {
        start = start.min(part.start);
        end = end.max(part.end);
    }
    (start < end && start >= node.range.start && end <= node.range.end).then_some(start..end)
}

impl<M: TextMetrics + Clone> EditorState<M> {
    pub(super) fn rendered(&self) -> bool {
        !self.reveal_syntax && !self.index.is_source()
    }

    /// Home, a document open, or a click to the left of a heading may
    /// name the source position just before its hidden prefix.
    pub(super) fn after_prefix(&self, at: usize) -> usize {
        let layout = self.layout();
        let Some(map) = self
            .block_containing(at)
            .and_then(|i| layout.block_display_map(i))
        else {
            return at;
        };
        let Some(index) = map.entry_at_source(at) else {
            return at;
        };
        let base = map.block().start;
        let mut pos = at;
        for entry in &map.entries()[index..] {
            if base + entry.source.start != pos || !entry.kind.block_marker().is_some_and(prefix) {
                break;
            }
            if entry.kind.block_marker() == Some(Role::HeadingHash)
                && pos != base
                && !map
                    .lines()
                    .iter()
                    .any(|l| l.content_display.start == entry.display.start)
            {
                break; // optional closing hashes
            }
            pos = base + entry.source.end;
        }
        pos
    }

    /// Skip hidden inline markers. Block prefixes can be removed with
    /// Backspace, and attachments are one deletion in either direction.
    pub(super) fn visible_unit(&self, forward: bool) -> Range<usize> {
        let mut pos = self.after_prefix(self.caret.offset);
        let layout = self.layout();
        let probe = if forward { pos } else { pos.saturating_sub(1) };
        if let Some(map) = self
            .block_containing(probe)
            .and_then(|i| layout.block_display_map(i))
        {
            let base = map.block().start;
            while let Some(i) =
                map.entry_at_source(if forward { pos } else { pos.saturating_sub(1) })
            {
                let entry = &map.entries()[i];
                let span = base + entry.source.start..base + entry.source.end;
                if (forward && !span.contains(&pos))
                    || (!forward && (pos <= span.start || pos > span.end))
                {
                    break;
                }
                match entry.kind {
                    DisplayKind::Hidden(None) => {
                        pos = if forward { span.end } else { span.start };
                    }
                    DisplayKind::Hidden(Some(_))
                    | DisplayKind::Widget { .. }
                    | DisplayKind::Math { .. } => return span,
                    _ => break,
                }
            }
        }
        if forward {
            self.next_char_range(pos)
        } else {
            self.prev_char_range(pos)
        }
    }

    pub(super) fn replace_visible(
        &mut self,
        range: Range<usize>,
        text: &str,
        group: GroupKind,
        outcome: &mut EditOutcome,
    ) {
        if self.type_formatted(&range, text, group, outcome) {
            return;
        }
        if !self.rendered()
            || (range.start == 0 && range.end == self.doc_end() && !range.is_empty())
        {
            self.replace_source(range, text, group, outcome);
            return;
        }
        let mut range = range;
        if range.is_empty() {
            if text.is_empty() {
                return;
            }
            let at = self.after_prefix(range.start);
            range = at..at;
            // An ordinary character inside a run needs no syntax inspection.
            if !text.starts_with(char::is_whitespace) && !text.contains('\n') {
                self.replace_source(range, text, group, outcome);
                return;
            }
        }
        let edit = self.protect_inline(range, text);
        self.replace_source_parked(edit.range, &edit.text, group, edit.park, outcome);
    }

    fn protect_inline<'a>(&self, mut range: Range<usize>, text: &'a str) -> Protected<'a> {
        let start = self.block_containing(range.start);
        let end = self.block_containing(range.end);
        let buffer = self.index.text_buffer();
        let mut close = Vec::new();
        let mut open = Vec::new();
        let split = text.contains('\n');
        let layout = self.layout();
        for block in [start, end.filter(|i| Some(*i) != start)]
            .into_iter()
            .flatten()
        {
            let Some(map) = layout.block_display_map(block) else {
                continue;
            };
            if !map
                .entries()
                .iter()
                .any(|e| matches!(e.kind, DisplayKind::Hidden(None) | DisplayKind::Math { .. }))
            {
                continue;
            }
            let parsed = self.index.parse_inline_tree_with(block, &self.definitions);
            // When the last glyph of a nested style is deleted, remove
            // empty wrappers from the inside out before resolving the
            // surviving pairs in document order.
            if text.is_empty() {
                for node in parsed.nodes.iter().rev() {
                    if node.range.start >= range.end || range.start >= node.range.end {
                        continue;
                    }
                    if let Some(inner) = body(node, &parsed.nodes) {
                        if range.start <= inner.start && range.end >= inner.end {
                            range.start = range.start.min(node.range.start);
                            range.end = range.end.max(node.range.end);
                        }
                    }
                }
            }
            for node in &parsed.nodes {
                let full = &node.range;
                if range.end <= full.start
                    || full.end <= range.start
                    || node.kind == InlineKind::Image
                {
                    continue;
                }
                let Some(inner) = body(node, &parsed.nodes) else {
                    continue;
                };
                if range.start <= inner.start && range.end >= inner.end {
                    // Deleting the last character also removes its empty
                    // wrapper. Replacing just the label retains its style.
                    if !text.is_empty()
                        && !split
                        && range.start >= full.start
                        && range.end <= full.end
                        && !matches!(
                            node.kind,
                            InlineKind::Math | InlineKind::MathBlock | InlineKind::Escape
                        )
                    {
                        range = inner;
                    } else {
                        range.start = range.start.min(full.start);
                        range.end = range.end.max(full.end);
                    }
                    continue;
                }
                if range.end <= inner.start {
                    if range.start < full.start {
                        range.end = full.start;
                    } else if range.is_empty() && text.starts_with(char::is_whitespace) {
                        range = full.start..full.start;
                    }
                    continue;
                }
                if range.start >= inner.end {
                    if range.end > full.end {
                        range.start = full.end;
                    } else if range.is_empty() && text.starts_with(char::is_whitespace) {
                        range = full.end..full.end;
                    }
                    continue;
                }
                // The edit consumes just one side of this pair. Leave
                // delimiters next to the surviving text. When splitting
                // a paragraph, close and reopen the styles on its two sides.
                if range.start < inner.start {
                    if range.start >= full.start {
                        range.start = inner.start;
                    } else {
                        open.push(full.start..inner.start);
                    }
                }
                if range.end > inner.end {
                    if range.end <= full.end {
                        range.end = inner.end;
                    } else {
                        close.push(inner.end..full.end);
                    }
                }
                if split && range.start >= inner.start && range.end <= inner.end {
                    if range.start > inner.start {
                        close.push(inner.end..full.end);
                    } else {
                        range.start = full.start;
                    }
                    if range.end < inner.end {
                        open.push(full.start..inner.start);
                    } else {
                        range.end = full.end;
                    }
                }
            }
        }
        if close.is_empty() && open.is_empty() {
            return Protected {
                range,
                text: Cow::Borrowed(text),
                park: None,
            };
        }
        let mut result = String::new();
        for r in close.into_iter().rev() {
            result.push_str(&buffer.slice_bytes(r).expect("inline closing boundary"));
        }
        result.push_str(text);
        let head = range.start + result.len();
        for r in open {
            result.push_str(&buffer.slice_bytes(r).expect("inline opening boundary"));
        }
        let at = if split {
            range.start + result.len()
        } else {
            head
        };
        Protected {
            range,
            text: Cow::Owned(result),
            park: Some(Selection::caret(Caret::before(at))),
        }
    }
}

struct Protected<'a> {
    range: Range<usize>,
    text: Cow<'a, str>,
    park: Option<Selection>,
}
