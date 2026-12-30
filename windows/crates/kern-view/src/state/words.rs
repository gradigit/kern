//! Word operations in the rendered editor visit visible graphemes.
//! The offsets returned to selection and history stay in Markdown bytes.
use super::*;

#[derive(PartialEq, Eq, Clone, Copy)]
enum Unit {
    Text(CharClass),
    Object,
    Structure,
}

impl<M: TextMetrics + Clone> EditorState<M> {
    /// Walk only the touched entries. A link destination or emphasis
    /// marker has no width and contributes no word boundary. Block syntax
    /// still separates words, and each attachment is a single unit.
    fn visible_letters(
        &self,
        at: usize,
        forward: bool,
        mut visit: impl FnMut(Range<usize>, Unit) -> bool,
    ) {
        let layout = self.layout();
        let buffer = self.index.text_buffer();
        let probe = if forward { at } else { at.saturating_sub(1) };
        let Some(mut block) = layout.block_at_source(probe) else {
            return;
        };
        let mut pos = at;
        loop {
            let Some(range) = layout.block_source_range(block) else {
                break;
            };
            let near = if forward { range.start } else { range.end };
            if (forward && pos < near) || (!forward && pos > near) {
                if !visit(pos.min(near)..pos.max(near), Unit::Structure) {
                    return;
                }
                pos = near;
            }
            // In a large file navigation can cross into an unmeasured page.
            // Standalone maps have absolute entries, resident ones are local.
            let fresh;
            let resident = layout.block_display_map(block);
            let (entries, base) = if let Some(map) = &resident {
                (map.entries(), range.start)
            } else if let Some(map) = self.block_map(block, Reveal::NONE) {
                fresh = map;
                (fresh.entries(), 0)
            } else {
                break;
            };
            let mut i = if forward {
                entries.partition_point(|e| base + e.source.end <= pos)
            } else {
                entries.partition_point(|e| base + e.source.start < pos)
            };
            while if forward { i < entries.len() } else { i > 0 } {
                if !forward {
                    i -= 1;
                }
                let entry = &entries[i];
                if forward {
                    i += 1;
                }
                let span = base + entry.source.start..base + entry.source.end;
                match entry.kind {
                    DisplayKind::Text { styles } => {
                        for (next, ch) in buffer.grapheme_heads_from_byte(pos, forward) {
                            let piece = pos.min(next)..pos.max(next);
                            let unit = if ch == '|'
                                && styles.contains(StyleSet::MARKER)
                                && layout.table_width(block).is_some()
                            {
                                Unit::Structure
                            } else {
                                Unit::Text(char_class(ch))
                            };
                            if !visit(piece, unit) {
                                return;
                            }
                            pos = next;
                            if (forward && pos >= span.end) || (!forward && pos <= span.start) {
                                break;
                            }
                        }
                    }
                    DisplayKind::Hidden(None) => {}
                    DisplayKind::Hidden(Some(_))
                    | DisplayKind::LineBreak
                    | DisplayKind::MarkdownBreak { .. } => {
                        if !visit(span.clone(), Unit::Structure) {
                            return;
                        }
                    }
                    DisplayKind::Widget { .. } | DisplayKind::Math { .. } => {
                        if !visit(span.clone(), Unit::Object) {
                            return;
                        }
                    }
                }
                pos = if forward { span.end } else { span.start };
            }
            if forward {
                block += 1;
            } else if block > 0 {
                block -= 1;
            } else {
                break;
            }
        }
    }

    pub(super) fn starts_word(&self, at: usize) -> bool {
        if !self
            .char_at(at)
            .is_some_and(|ch| char_class(ch) == CharClass::Word)
        {
            return false;
        }
        let buffer = self.index.text_buffer();
        match buffer
            .grapheme_heads_from_byte(at, false)
            .next()
            .map(|(_, ch)| char_class(ch))
        {
            Some(CharClass::Word) => false,
            Some(CharClass::Other) if self.rendered() => {
                // A punctuation character immediately before the stop
                // could be a hidden delimiter inside the same word.
                let mut start = true;
                self.visible_letters(at, false, |_, unit| {
                    start = unit != Unit::Text(CharClass::Word);
                    false
                });
                start
            }
            _ => true,
        }
    }

    pub(super) fn rendered_word_range(&self, offset: usize) -> Option<Range<usize>> {
        let mut kind = None;
        let mut range = offset..offset;
        self.visible_letters(offset, true, |part, unit| {
            if kind.is_none() {
                range = part;
                kind = Some(unit);
                return matches!(unit, Unit::Text(_));
            }
            if Some(unit) != kind {
                return false;
            }
            range.end = part.end;
            true
        });
        match kind? {
            Unit::Object => Some(range),
            Unit::Structure => None,
            Unit::Text(_) => {
                self.visible_letters(range.start, false, |part, unit| {
                    if Some(unit) != kind {
                        return false;
                    }
                    range.start = part.start;
                    true
                });
                Some(range)
            }
        }
    }

    /// Forward consumes a word then separators. Backward consumes separators
    /// then a word. The next word can begin after several hidden markers.
    /// Keep the consumed text separate so deletion leaves those markers
    /// with their word, including a link's original destination and title.
    pub(super) fn rendered_word_step(
        &self,
        at: usize,
        forward: bool,
        deleting: bool,
    ) -> (usize, Range<usize>) {
        let mut target = if forward { self.doc_end() } else { 0 };
        let mut text = None::<Range<usize>>;
        let mut second = false;
        let start = if deleting { self.after_prefix(at) } else { at };
        self.visible_letters(start, forward, |span, unit| {
            if deleting && unit == Unit::Structure {
                return false;
            }
            if forward {
                let word = matches!(unit, Unit::Text(CharClass::Word) | Unit::Object);
                if (second && word) || (unit == Unit::Object && text.is_some()) {
                    target = span.start;
                    return false;
                }
                second |= unit != Unit::Text(CharClass::Word);
            } else {
                if second && unit != Unit::Text(CharClass::Word) {
                    return false;
                }
                second |= unit == Unit::Text(CharClass::Word);
                target = span.start;
            }
            if let Some(extent) = &mut text {
                extent.start = extent.start.min(span.start);
                extent.end = extent.end.max(span.end);
            } else {
                text = Some(span);
            }
            forward || unit != Unit::Object
        });
        (target, text.unwrap_or(at..at))
    }
}
