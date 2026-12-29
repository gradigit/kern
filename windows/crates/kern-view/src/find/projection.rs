//! A revision's search text is independent of caret reveal and screen layout.
//! Plain views can search the shared rope itself. A rendered view also has
//! a compact map back to source bytes at each change of offset.
use super::{document, index::Matches, FindQuery, FindState};
use kern_core::{
    decoration::DocumentDecorator, BlockIndex, DefinitionMap, DisplayKind, DisplayMap, PieceKind,
    StyleSet, TextBuffer,
};
use std::ops::Range;
mod packed;
use packed::{Markers, Parts};
mod parallel;
mod replacement;
#[cfg(test)]
mod tests;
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
    parts: Parts,
    markup: Markers,
}

/// Between these boundaries source bytes and display bytes advance together.
/// A nonzero end denotes an atomic substitution with its own source extent.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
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

    /// Find only needs visible bytes and source ownership. Avoid UTF-16
    /// line geometry, widget cloning and three rope seeks per block. Formula
    /// blocks use the normal display path to share its line splitting rules.
    fn read(
        index: &BlockIndex,
        definitions: &DefinitionMap,
        positions: Range<usize>,
        capacity: usize,
        mut cancelled: impl FnMut() -> bool,
    ) -> Option<Self> {
        let mut scratch = Vec::new();
        let mut view = Self {
            text: String::with_capacity(capacity),
            ..Self::default()
        };
        let mut decorator = DocumentDecorator::default();
        let mut pieces = Vec::new();
        let final_piece = positions.end == index.blocks().len();
        let last = index.visit_block_sources(positions, |position, start, leading, source| {
            if cancelled() {
                return false;
            }
            let gap_start = start - leading.len();
            for i in memchr::memchr2_iter(b'\r', b'\n', leading.as_bytes()) {
                view.push(&leading[i..i + 1], gap_start + i, 0);
            }
            let range = start..start + source.len();
            let parsed = decorator.block(index, position, start, source, definitions, &mut pieces);
            let block = &index.blocks()[position];
            let mut markup = block.shared_syntax();
            let mut math = false;
            for piece in &pieces {
                match piece.kind {
                    PieceKind::Hidden { .. } => markup = true,
                    PieceKind::Text { styles } if styles.contains(StyleSet::MATH) => {
                        markup = true;
                        math = true;
                        break;
                    }
                    _ => {}
                }
            }
            if block.starts_block() && markup {
                if let Some(tree) = index.shared_inline_tree(position, definitions) {
                    Markup::extend(&mut view.markup, tree, &mut scratch);
                } else {
                    Markup::extend(&mut view.markup, &parsed, &mut scratch);
                }
            }
            if math {
                view.append(&DisplayMap::from_pieces(source, range, &pieces, 0));
            } else {
                for piece in &pieces {
                    let at = piece.range.start;
                    let end = piece.range.end;
                    match piece.kind {
                        PieceKind::Text { .. } => {
                            view.push(&source[at - start..end - start], at, 0)
                        }
                        PieceKind::Widget { .. } => view.push("\u{fffc}", at, end),
                        PieceKind::Hidden { .. } | PieceKind::HiddenBlock { .. } => {}
                    }
                }
            }
            true
        })?;
        if final_piece {
            let buffer = index.text_buffer();
            view.gap(buffer, last..buffer.len_bytes());
        }
        Some(view)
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
        if matches.is_empty() || self.parts.identity() {
            return Some(matches);
        }
        let mut out = Matches::new(query.text.len());
        let mut offsets = self.parts.iter().peekable();
        let mut part = offsets.next()?;
        for (n, range) in matches.iter_from(0).enumerate() {
            if n % 4096 == 0 && cancelled() {
                return None;
            }
            while offsets.peek().is_some_and(|p| p.offset <= range.start) {
                part = offsets.next()?;
            }
            let a = part;
            let start = if a.atom_end > 0 {
                a.source
            } else {
                a.source + (range.start - a.offset)
            };
            while offsets.peek().is_some_and(|p| p.offset < range.end) {
                part = offsets.next()?;
            }
            let b = part;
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
                offsets.peek().map_or(self.text.len(), |p| p.offset)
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
        cancelled: impl FnMut() -> bool,
    ) -> Option<Self> {
        if index.is_source() {
            return Some(Self::plain(index.text_buffer().clone()));
        }
        let view = Projection::read(
            index,
            definitions.unwrap_or_else(|| index.definitions()),
            0..index.blocks().len(),
            index.text_buffer().len_bytes(),
            cancelled,
        )?;
        Some(Self::from_projection(index.text_buffer().clone(), view))
    }

    fn from_projection(source: TextBuffer, view: Projection) -> Self {
        let identity = view.text.len() == source.len_bytes() && view.parts.identity();
        Self {
            source,
            visible: (!identity).then_some(view),
        }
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
            v.text.capacity() + v.parts.bytes.capacity() + v.markup.bytes.capacity()
        })
    }
}
