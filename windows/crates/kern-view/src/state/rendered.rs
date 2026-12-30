//! Edits in the rendered view use the current display map to find visible
//! characters. For edits crossing inline syntax, only the endpoint blocks
//! can have a delimiter whose partner is outside the edit. Keep or move
//! those delimiters in the same history record as the user's change.
use super::*;
use kern_core::{BlockMarkerRole as Role, InlineKind};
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

impl<M: TextMetrics + Clone> EditorState<M> {
    pub(super) fn rendered(&self) -> bool {
        !self.reveal_syntax && !self.index.is_source()
    }

    /// Home, a document open, or a click to the left of a heading may
    /// name the source position just before its hidden prefix.
    pub(super) fn after_prefix(&self, at: usize) -> usize {
        let layout = self.layout();
        let Some(map_index) = self.block_containing(at) else {
            return at;
        };
        let Some(map) = layout.block_display_map(map_index) else {
            return at;
        };
        let Some(index) = map.entry_at_source(at) else {
            return at;
        };
        let base = map.block().start;
        let entries = map.entries();
        // A rendered fence header is chrome. Inserting before it would
        // turn the entire listing into a paragraph. A literal view never
        // comes through this path. Keep a just-typed unfinished info line
        // editable until there is a physical break after it.
        let block = &self.index.blocks()[map_index];
        if block.semantic_leaf() == BlockKind::FencedCode {
            let buffer = self.index.text_buffer();
            // A delimiter can be indented. A caret to its left or on the
            // delimiter's own line break has the same insertion point.
            let marker = |n: usize| {
                entries
                    .get(n)
                    .is_some_and(|e| e.kind.block_marker() == Some(Role::CodeFence))
            };
            let fence = marker(index)
                || (index > 0
                    && matches!(entries[index].kind, DisplayKind::LineBreak)
                    && marker(index - 1))
                || (marker(index + 1) && !matches!(entries[index].kind, DisplayKind::LineBreak));
            if fence {
                let group = self.index.logical_blocks(map_index);
                let first = buffer.char_to_line(self.index.blocks()[group.start].range.start);
                let line = buffer.char_to_line(buffer.byte_to_char(at));
                if line == first {
                    if let Some(start) = buffer.line_to_char(line + 1) {
                        return buffer.char_to_byte(start);
                    }
                } else if line
                    == buffer.char_to_line(self.index.blocks()[group.end - 1].range.end - 1)
                {
                    if line == first + 1 {
                        return buffer
                            .char_to_byte(buffer.line_to_char(line).expect("closing line"));
                    }
                    if let Some(prev) = buffer.line_range(line - 1) {
                        return buffer.char_to_byte(prev.end);
                    }
                }
            }
        }
        // A nested list can have visible indent bytes between its quote
        // and bullet. Home and mouse hits in that margin must edit the
        // item, not the line break before it. Check the live marker so a
        // continuation carrying its parent's indexed path is unaffected.
        let mut pos = at;
        for (i, entry) in entries.iter().enumerate().skip(index) {
            if matches!(entry.kind, DisplayKind::Text { styles } if styles.is_empty())
                && matches!(
                    entries.get(i + 1).and_then(|next| next.kind.block_marker()),
                    Some(Role::ListMarker | Role::TaskBox { .. })
                )
            {
                pos = base + entry.source.end;
                continue;
            }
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
                if entry.kind.block_marker() == Some(Role::CodeFence) {
                    return pos..pos;
                }
                // The breaks separating the code from its two fences are
                // structural. Removing either would expose the delimiter.
                if matches!(entry.kind, DisplayKind::LineBreak)
                    && ((forward && self.after_prefix(span.end) < span.end)
                        || (!forward && self.after_prefix(span.start) > span.start))
                {
                    return pos..pos;
                }
                match entry.kind {
                    DisplayKind::Hidden(None) => {
                        pos = if forward { span.end } else { span.start };
                    }
                    DisplayKind::Hidden(Some(_))
                    | DisplayKind::MarkdownBreak { .. }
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
            if !text.ends_with('\n') && self.on_empty_fence(at) {
                let replacement = format!("{text}\n");
                self.replace_source_parked(
                    range,
                    &replacement,
                    GroupKind::None,
                    Some(Selection::caret(Caret::before(at + text.len()))),
                    outcome,
                );
                return;
            }
            // An ordinary character inside a run needs no syntax inspection.
            if !text.starts_with(char::is_whitespace) && !text.contains('\n') {
                self.replace_source(range, text, group, outcome);
                return;
            }
        }
        let edit = self.protect_inline(range, text, text.contains('\n'));
        self.replace_source_parked(edit.range, &edit.text, group, edit.park, outcome);
    }

    fn on_empty_fence(&self, at: usize) -> bool {
        let Some(position) = self.block_containing(at) else {
            return false;
        };
        let block = &self.index.blocks()[position];
        if block.semantic_leaf() != BlockKind::FencedCode || !block.starts_block() {
            return false;
        }
        let layout = self.layout();
        let Some(map) = layout.block_display_map(position) else {
            return false;
        };
        let lines = map.lines();
        if lines.len() != 2 || map.block().start + lines[1].source.start != at {
            return false;
        }
        map.entries().iter().any(|e| {
            e.source.start >= lines[1].source.start
                && e.kind.block_marker() == Some(Role::CodeFence)
        })
    }

    // A generated table break must also split inline code and reopen it
    // on the next line. A pasted or typed literal tag inside code stays text.
    pub(super) fn insert_cell_break(&mut self, range: Range<usize>, outcome: &mut EditOutcome) {
        let edit = self.protect_inline(range, "<br>", true);
        self.replace_source_parked(edit.range, &edit.text, GroupKind::None, edit.park, outcome);
    }

    fn protect_inline<'a>(
        &self,
        mut range: Range<usize>,
        text: &'a str,
        split: bool,
    ) -> Protected<'a> {
        let start = self.block_containing(range.start);
        let end = self.block_containing(range.end);
        let buffer = self.index.text_buffer();
        let mut close = Vec::new();
        let mut open = Vec::new();
        let boundary = split || text.starts_with(char::is_whitespace);
        let mut split_emphasis = false;
        let layout = self.layout();
        let mut previous = None;
        for block in [start, end.filter(|i| Some(*i) != start)]
            .into_iter()
            .flatten()
        {
            let parsed =
                if let Some(shared) = self.index.shared_inline_tree(block, &self.definitions) {
                    // Both endpoints may be in different pages of one node.
                    // Resolve it once with the original delimiter boundaries.
                    let first = self.index.logical_blocks(block).start;
                    if previous == Some(first) {
                        continue;
                    }
                    previous = Some(first);
                    Cow::Borrowed(shared)
                } else {
                    let Some(map) = layout.block_display_map(block) else {
                        continue;
                    };
                    if !map.entries().iter().any(|e| {
                        matches!(e.kind, DisplayKind::Hidden(None) | DisplayKind::Math { .. })
                    }) {
                        continue;
                    }
                    Cow::Owned(self.index.parse_inline_tree_with(block, &self.definitions))
                };
            // When the last glyph of a nested style is deleted, remove
            // empty wrappers from the inside out before resolving the
            // surviving pairs in document order.
            if text.is_empty() {
                for node in parsed.nodes.iter().rev() {
                    if node.range.start >= range.end || range.start >= node.range.end {
                        continue;
                    }
                    if let Some(inner) = node.body_range(&parsed.nodes) {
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
                let Some(inner) = node.body_range(&parsed.nodes) else {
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
                    } else if range.is_empty() && boundary {
                        range = full.start..full.start;
                    }
                    continue;
                }
                if range.start >= inner.end {
                    if range.end > full.end {
                        range.start = full.end;
                    } else if range.is_empty() && boundary {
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
                    split_emphasis = matches!(
                        node.kind,
                        InlineKind::Emphasis | InlineKind::Strong | InlineKind::Strikethrough
                    );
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
        // Emphasis cannot open onto whitespace or close just after it.
        // Keep the original spaces on their respective sides of the split
        // while moving the delimiters snugly against their visible words.
        let original = range.clone();
        if split_emphasis && range.is_empty() && !close.is_empty() && !open.is_empty() {
            let spaces = |forward| {
                buffer
                    .chars_from_byte(original.start, forward)
                    .take_while(|ch| ch.is_whitespace() && !matches!(ch, '\r' | '\n'))
                    .map(char::len_utf8)
                    .sum::<usize>()
            };
            range.start -= spaces(false);
            range.end += spaces(true);
        }
        for r in close.into_iter().rev() {
            result.push_str(&buffer.slice_bytes(r).expect("inline closing boundary"));
        }
        if range.start < original.start {
            result.push_str(&buffer.slice_bytes(range.start..original.start).unwrap());
        }
        result.push_str(text);
        if range.end > original.end {
            result.push_str(&buffer.slice_bytes(original.end..range.end).unwrap());
        }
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
