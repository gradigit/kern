//! Inline formatting armed with an empty selection. Do not insert empty
//! delimiter pairs. These can have block meanings on blank lines.
//! Keep the closing marker just after the typing position. Whitespace at
//! its edge must stay outside it until more word content is typed.

use super::*;
use crate::InlineFormat;

#[derive(Debug, Default)]
pub(super) struct Typing {
    styles: Vec<InlineFormat>,
    close: String,
    /// Position of the closing syntax. Trailing whitespace, if any, runs
    /// from its end to the caret. None until the first actual input.
    end: Option<usize>,
}

impl Typing {
    pub(super) fn clear(&mut self) {
        self.styles.clear();
        self.close.clear();
        self.end = None;
    }

    fn toggle(&mut self, format: InlineFormat) {
        if self.styles.contains(&format) {
            self.styles.retain(|&s| s != format);
        } else {
            if format == InlineFormat::Code || self.styles.contains(&InlineFormat::Code) {
                self.styles.clear();
            }
            self.styles.push(format);
        }
        self.close.clear();
        for style in self.styles.iter().rev() {
            self.close.push_str(style.marker().0);
        }
    }
}

impl<M: TextMetrics + Clone> EditorState<M> {
    /// Carry only closed inline styles at the end of a run. Styles crossing
    /// the split already have a new opening delimiter in the edit. Using
    /// parsed nodes avoids inheriting a link or the strike on a checked task.
    pub(super) fn styles_after_break(&self, block: Option<usize>, at: usize) -> Typing {
        let mut next = Typing::default();
        for &style in &self.typing.styles {
            next.toggle(style);
        }
        let Some(i) = block else {
            return next;
        };
        let layout = self.layout();
        let Some(map) = layout.block_display_map(i) else {
            return next;
        };
        let base = map.block().start;
        let entries = map.entries();
        let after = entries.partition_point(|e| base + e.source.end <= at);
        let mut visible = at;
        for entry in entries[..after].iter().rev() {
            if base + entry.source.end != visible
                || !matches!(entry.kind, DisplayKind::Hidden(None))
            {
                break;
            }
            visible = base + entry.source.start;
        }
        if visible == at
            && !matches!(
                entries.get(after).map(|e| &e.kind),
                Some(DisplayKind::Hidden(None))
            )
        {
            return next;
        }
        let parsed = self
            .index
            .shared_inline_tree(i, &self.definitions)
            .map(std::borrow::Cow::Borrowed)
            .unwrap_or_else(|| {
                std::borrow::Cow::Owned(self.index.parse_inline_tree_with(i, &self.definitions))
            });
        for node in &parsed.nodes {
            let format = match node.kind {
                kern_core::InlineKind::Strong => InlineFormat::Bold,
                kern_core::InlineKind::Emphasis => InlineFormat::Italic,
                kern_core::InlineKind::Code => InlineFormat::Code,
                kern_core::InlineKind::Strikethrough => InlineFormat::Strike,
                _ => continue,
            };
            if !next.styles.contains(&format)
                && node
                    .body_range(&parsed.nodes)
                    .is_some_and(|body| (visible..=at).contains(&body.end))
            {
                next.toggle(format);
            }
        }
        next
    }

    /// A formatting shortcut armed for the next character.
    pub fn typing_style(&self, format: InlineFormat) -> bool {
        self.typing.styles.contains(&format)
    }

    pub(super) fn toggle_format(&mut self, format: InlineFormat, outcome: &mut EditOutcome) {
        let armed = self.rendered() && self.selection.is_collapsed();
        if armed && !self.typing.styles.is_empty() {
            self.history.seal();
            outcome.selection_changed = true;
            if let Some(end) = self.typing.end {
                let turn_off = self.typing_style(format);
                let at = self.caret.offset.max(end + self.typing.close.len());
                self.caret = Caret::before(at);
                self.selection = Selection::caret(self.caret);
                self.typing.clear();
                if turn_off {
                    return;
                }
            }
            self.typing.toggle(format);
            return;
        }
        // Literal lines have no semantic blocks. Parse Markdown only on
        // demand for a formatting command in source mode.
        let parsed = self.index.is_source().then(|| self.index.reindexed(false));
        let index = parsed.as_ref().unwrap_or(&self.index);
        let block = Self::block_in(index, self.selection.range().start);
        if self.selection.is_collapsed() && Self::code_at(index, self.caret.offset) {
            return;
        }
        let definitions = if parsed.is_some() {
            index.definitions()
        } else {
            &self.definitions
        };
        if let Some(edit) = format.edit(index, block, self.selection, definitions, !self.rendered())
        {
            if armed && edit.range.is_empty() {
                self.history.seal();
                self.typing.toggle(format);
                outcome.selection_changed = true;
                return;
            }
            self.typing.clear();
            self.replace_source_parked(
                edit.range,
                &edit.replacement,
                GroupKind::None,
                Some(edit.selection),
                outcome,
            );
        } else {
            outcome.format_unavailable = true;
        }
    }

    pub(super) fn type_formatted(
        &mut self,
        range: &Range<usize>,
        text: &str,
        group: GroupKind,
        outcome: &mut EditOutcome,
    ) -> bool {
        if self.typing.styles.is_empty() {
            return false;
        }
        if text.contains(['\r', '\n'])
            || !range.is_empty()
            || range.start != self.caret.offset
            || !self.rendered()
        {
            self.typing.clear();
            return false;
        }
        let body = text.trim_end();
        let tail = &text[body.len()..];
        let end = self.typing.end;
        if end.is_some() && body.is_empty() {
            let pos = range
                .start
                .max(end.unwrap_or_default() + self.typing.close.len());
            self.replace_source(pos..pos, text, group, outcome);
            return true;
        }
        let mut start = self.after_prefix(range.start);
        let mut stop = start;
        if let Some(end) = end {
            if start == end && tail.is_empty() {
                self.replace_source(start..start, text, group, outcome);
                self.typing.end = Some(start + text.len());
                return true;
            }
            start = end;
            stop = stop.max(end + self.typing.close.len());
        } else if body.is_empty() {
            self.replace_source(start..start, text, group, outcome);
            return true;
        }
        let mut replacement = String::new();
        if let Some(end) = end {
            let gap = end + self.typing.close.len()..stop;
            if !gap.is_empty() {
                if let Some(space) = self.index.text_buffer().slice_bytes(gap) {
                    replacement.push_str(&space);
                }
            }
            replacement.push_str(body);
        } else {
            let content = body.trim_start();
            replacement.push_str(&body[..body.len() - content.len()]);
            for style in &self.typing.styles {
                replacement.push_str(style.marker().0);
            }
            replacement.push_str(content);
        }
        let new_end = start + replacement.len();
        replacement.push_str(&self.typing.close);
        replacement.push_str(tail);
        let park = if tail.is_empty() {
            new_end
        } else {
            start + replacement.len()
        };
        self.replace_source_parked(
            start..stop,
            &replacement,
            group,
            Some(Selection::caret(Caret::before(park))),
            outcome,
        );
        if self.caret.offset == park {
            self.typing.end = Some(new_end);
        } else {
            self.typing.clear();
        }
        true
    }
}
