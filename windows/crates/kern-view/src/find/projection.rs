//! A revision's search text is independent of caret reveal and screen layout.
//! Plain views can search the shared rope itself. A rendered view also has
//! a compact map back to source bytes at each change of offset.
use super::{document, index::Matches, FindQuery, FindState};
use kern_core::{
    BlockIndex, DefinitionMap, DisplayKind, DisplayMap, InlineCache, Reveal, StyleSet, TextBuffer,
};
use std::ops::Range;
mod replacement;
use replacement::Markup;

/// A searchable snapshot. Construct once per revision, then reuse it across
/// query edits and navigation. Never retain the layout or a window handle.
#[derive(Debug, PartialEq)]
pub struct SearchDocument {
    source: TextBuffer,
    visible: Option<Projection>,
}

#[derive(Debug, Default, PartialEq)]
struct Projection {
    text: String,
    parts: Vec<Part>,
    markup: Vec<Markup>,
}

/// Between these boundaries source bytes and display bytes advance together.
/// A nonzero end denotes an atomic substitution with its own source extent.
#[derive(Debug, PartialEq)]
struct Part {
    offset: usize,
    source: usize,
    atom_end: usize,
}

impl Projection {
    fn push(&mut self, text: &str, source: usize, atom_end: usize) {
        if text.is_empty() {
            return;
        }
        let offset = self.text.len();
        let continuous = self.parts.last().is_some_and(|p| {
            atom_end == 0 && p.atom_end == 0 && p.source + (offset - p.offset) == source
        });
        if !continuous {
            self.parts.push(Part {
                offset,
                source,
                atom_end,
            });
        }
        self.text.push_str(text);
    }

    fn gap(&mut self, source: &TextBuffer, range: Range<usize>) {
        if range.is_empty() {
            return;
        }
        if range.len() == 1 && source.char_at(source.byte_to_char(range.start)) == Some('\n') {
            self.push("\n", range.start, 0);
            return;
        }
        if let Some(gap) = source.slice_bytes(range.clone()) {
            for (i, b) in gap.bytes().enumerate() {
                if b == b'\n' || b == b'\r' {
                    self.push(&gap[i..i + 1], range.start + i, 0);
                }
            }
        }
    }

    fn append(&mut self, map: &DisplayMap) {
        let base = map.block().start;
        for entry in map.entries() {
            let start = entry.source.start;
            let end = entry.source.end;
            let raw = &map.source()[start - base..end - base];
            match &entry.kind {
                DisplayKind::Text { .. } => self.push(raw, start, 0),
                DisplayKind::LineBreak if !entry.display.is_empty() => self.push(raw, start, 0),
                DisplayKind::Widget { .. } => self.push("\u{fffc}", start, end),
                DisplayKind::Math { styles, .. } if styles.contains(StyleSet::MATH_PANEL) => {
                    self.push("\u{fffc}", start, end)
                }
                DisplayKind::Math { text, .. } => {
                    kern_core::math::visit_latex(raw, text, |r, shown| {
                        let atom_end = if raw[r.clone()] == text[shown.clone()] {
                            0
                        } else {
                            start + r.end
                        };
                        self.push(&text[shown], start + r.start, atom_end);
                    });
                }
                _ => {}
            }
        }
    }

    /// Map the start to the first visible byte after hidden syntax, and
    /// the end to the last visible byte before it. The two endpoints can
    /// belong to different runs, e.g. a phrase containing a bold word.
    fn restore(
        &self,
        query: &FindQuery,
        matches: Matches,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Option<Matches> {
        if self.parts.is_empty()
            || (self.parts.len() == 1 && self.parts[0].source == 0 && self.parts[0].atom_end == 0)
        {
            return Some(matches);
        }
        let mut out = Matches::new(query.text.len());
        let mut at = 0;
        for (n, range) in matches.iter_from(0).enumerate() {
            if n % 4096 == 0 && cancelled() {
                return None;
            }
            while self
                .parts
                .get(at + 1)
                .is_some_and(|p| p.offset <= range.start)
            {
                at += 1;
            }
            let a = &self.parts[at];
            let start = if a.atom_end > 0 {
                a.source
            } else {
                a.source + (range.start - a.offset)
            };
            while self.parts.get(at + 1).is_some_and(|p| p.offset < range.end) {
                at += 1;
            }
            let b = &self.parts[at];
            let end = if b.atom_end > 0 {
                b.atom_end
            } else {
                b.source + (range.end - b.offset)
            };
            let left = if a.atom_end > 0 {
                a.offset
            } else {
                range.start
            };
            let right = if b.atom_end > 0 {
                self.parts.get(at + 1).map_or(self.text.len(), |p| p.offset)
            } else {
                range.end
            };
            // A result crossing hidden punctuation, or changing width
            // inside a command, needs its original display bytes so an
            // identity replacement can leave its Markdown alone.
            if a.offset != b.offset || a.atom_end != 0 {
                out.partial.push(super::index::PartialToken {
                    rank: out.len(),
                    left: left..range.start,
                    right: range.end..right,
                });
            }
            out.push(start..end);
        }
        Some(out)
    }
}

impl SearchDocument {
    /// Search exact Markdown source.
    pub fn plain(source: TextBuffer) -> Self {
        Self {
            source,
            visible: None,
        }
    }

    /// Project an existing Markdown index. Source mode needs no projection.
    pub fn build(
        index: &BlockIndex,
        definitions: Option<&DefinitionMap>,
        mut cancelled: impl FnMut() -> bool,
    ) -> Option<Self> {
        let source = index.text_buffer().clone();
        if index.is_source() {
            return Some(Self::plain(source));
        }
        let mut view = Projection {
            text: String::with_capacity(source.len_bytes()),
            ..Projection::default()
        };
        let mut cache = InlineCache::with_capacity(1);
        let mut cursor = 0;
        for position in 0..index.blocks().len() {
            if cancelled() {
                return None;
            }
            let map = DisplayMap::build_with_definitions(
                &mut cache,
                index,
                position,
                Reveal::NONE,
                0,
                true,
                definitions,
            );
            view.gap(&source, cursor..map.block().start);
            if index.blocks()[position].starts_block()
                && (index.blocks()[position].shared_syntax()
                    || map.entries().iter().any(|e| {
                        matches!(e.kind, DisplayKind::Hidden(None) | DisplayKind::Math { .. })
                    }))
            {
                let definitions = definitions.unwrap_or_else(|| index.definitions());
                if let Some(tree) = index.shared_inline_tree(position, definitions) {
                    Markup::extend(&mut view.markup, tree);
                } else {
                    let parsed = cache.parse_tree_with_source(
                        index,
                        position,
                        definitions,
                        map.source(),
                        map.block().start,
                    );
                    Markup::extend(&mut view.markup, &parsed);
                }
            }
            view.append(&map);
            cursor = map.block().end;
        }
        view.gap(&source, cursor..source.len_bytes());
        let identity = view.text.len() == source.len_bytes()
            && view.parts.len() <= 1
            && view
                .parts
                .first()
                .map_or(true, |p| p.atom_end == 0 && p.source == 0);
        Some(Self {
            source,
            visible: (!identity).then_some(view),
        })
    }

    /// The original immutable Markdown text.
    pub fn source(&self) -> &TextBuffer {
        &self.source
    }

    /// Match the entire snapshot. A caller can abandon an outdated request
    /// between chunks without delivering partial results.
    pub fn search(
        &self,
        text: impl Into<String>,
        mut cancelled: impl FnMut() -> bool,
    ) -> Option<FindState> {
        let query = FindQuery::document(text);
        let matches = if let Some(view) = &self.visible {
            let mut input = view.text.as_str();
            let chunks = std::iter::from_fn(|| {
                if input.is_empty() {
                    return None;
                }
                let mut n = input.len().min(8192);
                while !input.is_char_boundary(n) {
                    n -= 1;
                }
                let (chunk, rest) = input.split_at(n);
                input = rest;
                Some(chunk)
            });
            let (matches, _) = document::scan(chunks, &query, usize::MAX, &mut cancelled)?;
            view.restore(&query, matches, &mut cancelled)?
        } else {
            document::scan(self.source.chunks(), &query, usize::MAX, &mut cancelled)?.0
        };
        Some(FindState {
            query,
            matches,
            active: None,
            truncated: false,
        })
    }

    /// Bytes retained for the display projection, excluding the shared rope.
    pub fn projection_bytes(&self) -> usize {
        self.visible.as_ref().map_or(0, |v| {
            v.text.capacity()
                + v.parts.capacity() * std::mem::size_of::<Part>()
                + v.markup.capacity() * std::mem::size_of::<Markup>()
        })
    }
}
