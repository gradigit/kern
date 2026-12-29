//! Compose a single source edit from any number of visible matches.
//! Both the search result cursor and the syntax cursor only go forward.
use super::SearchDocument;
use crate::{FindState, Replacement};
use kern_core::{InlineKind, InlineParse, TextBuffer};
use std::{cmp::Reverse, ops::Range};

#[derive(Debug, PartialEq)]
pub(super) struct Markup {
    outer: Range<usize>,
    body: Range<usize>,
    escape: bool,
    flanking: bool,
}

impl Markup {
    pub(super) fn extend(out: &mut Vec<Self>, tree: &InlineParse) {
        let first = out.len();
        for node in &tree.nodes {
            if node.kind == InlineKind::Image {
                continue;
            }
            if let Some(body) = node.body_range(&tree.nodes) {
                out.push(Self {
                    outer: node.range.clone(),
                    body,
                    escape: node.kind == InlineKind::Escape,
                    flanking: matches!(
                        node.kind,
                        InlineKind::Emphasis | InlineKind::Strong | InlineKind::Strikethrough
                    ),
                });
            }
        }
        // Nested nodes and a following escape may be in different arenas.
        // At the same byte the outermost pair must come first.
        out[first..].sort_unstable_by_key(|n| (n.outer.start, Reverse(n.outer.end)));
    }
}

struct Pairs<'a> {
    source: &'a TextBuffer,
    remaining: &'a [Markup],
    active: Vec<&'a Markup>,
    close: Vec<Range<usize>>,
    open: Vec<Range<usize>>,
}

impl Pairs<'_> {
    fn adjust(
        &mut self,
        mut range: Range<usize>,
        delete: bool,
        bounds: Range<usize>,
    ) -> Range<usize> {
        self.close.clear();
        self.open.clear();
        self.active.retain(|p| p.outer.end > range.start);
        while let Some(pair) = self.remaining.first() {
            if pair.outer.start >= range.end {
                break;
            }
            if pair.outer.end > range.start {
                self.active.push(pair);
            }
            self.remaining = &self.remaining[1..];
        }
        // Drop any wrapper that would be left empty. A replacement inside
        // a styled span inherits its opening style, including a link label.
        for p in self.active.iter().rev() {
            if range.start <= p.body.start
                && range.end >= p.body.end
                && (delete || p.escape || range.start < p.body.start)
            {
                range.start = range.start.min(p.outer.start);
                range.end = range.end.max(p.outer.end);
            }
        }
        let mut trim_before = bounds.start;
        let mut trim_after = bounds.end;
        let mut leading = false;
        let mut trailing = false;
        for p in &self.active {
            if range.start <= p.outer.start && range.end >= p.outer.end {
                continue;
            }
            let inside_left = range.start >= p.body.start && range.start < p.body.end;
            let inside_right = range.end > p.body.start && range.end <= p.body.end;
            if inside_left && !inside_right && range.end >= p.outer.end {
                self.close.push(p.body.end..p.outer.end);
                if p.flanking && delete {
                    leading = true;
                    trim_before = trim_before.max(p.body.start);
                }
            }
            if !inside_left && inside_right && range.start <= p.outer.start {
                self.open.push(p.outer.start..p.body.start);
                if p.flanking {
                    trailing = true;
                    trim_after = trim_after.min(p.body.end);
                }
            }
        }
        // Whitespace exposed by the edit belongs outside emphasis. It
        // must not strand a delimiter against a space, nor consume the
        // neighboring search result when replacing many at once.
        if leading {
            let end = range.start;
            for c in self.source.chars_from_byte(end, false) {
                if !c.is_whitespace() || range.start <= trim_before {
                    break;
                }
                range.start -= c.len_utf8();
            }
            if range.start != end {
                self.close.insert(0, range.start..end);
            }
        }
        if trailing {
            let start = range.end;
            for c in self.source.chars_from_byte(start, true) {
                if !c.is_whitespace() || range.end >= trim_after {
                    break;
                }
                range.end += c.len_utf8();
            }
            if range.end != start {
                self.open.insert(0, start..range.end);
            }
        }
        range
    }

    fn write(&self, out: &mut String, replacement: &str) -> Option<()> {
        out.push_str(replacement);
        // The replacement inherits the style at the start. Close its
        // unmatched delimiters, then reopen those of the surviving tail.
        for part in self.close.iter().rev().chain(&self.open) {
            out.push_str(&self.source.slice_bytes(part.clone())?);
        }
        Some(())
    }
}

/// Copy the untouched gaps between results directly from the rope. Even
/// a replacement with millions of results performs just one sequential
/// walk, without per-match slicing or a second copy of the input.
struct Gaps<'a, I> {
    chunks: I,
    current: &'a str,
    base: usize,
}
impl<'a, I: Iterator<Item = &'a str>> Gaps<'a, I> {
    fn copy(&mut self, range: Range<usize>, out: &mut String) -> Option<()> {
        if range.start > range.end {
            return None;
        }
        if range.is_empty() {
            return Some(());
        }
        let mut at = range.start;
        while at < range.end {
            while self.base + self.current.len() <= at {
                self.base += self.current.len();
                self.current = self.chunks.next()?;
            }
            let end = range.end.min(self.base + self.current.len());
            out.push_str(self.current.get(at - self.base..end - self.base)?);
            at = end;
        }
        Some(())
    }
}

impl SearchDocument {
    /// Form an exact source edit for the active result or all results of
    /// this snapshot. Never rescan replacement text as part of the search.
    pub fn replacement(
        &self,
        results: &FindState,
        replacement: &str,
        all: bool,
    ) -> Option<Replacement> {
        if results.truncated() && all {
            return None;
        }
        let first = if all { 0 } else { results.active_index()? };
        let count = if all { results.match_count() } else { 1 };
        let mut hits = results.matches.iter_from(first).take(count).peekable();
        let mut pairs = Pairs {
            source: &self.source,
            remaining: self.visible.as_ref().map_or(&[], |v| v.markup.as_slice()),
            active: Vec::new(),
            close: Vec::new(),
            open: Vec::new(),
        };
        let mut gaps = Gaps {
            chunks: self.source.chunks(),
            current: "",
            base: 0,
        };
        let mut output = String::new();
        if count > 1 {
            output
                .try_reserve(replacement.len().checked_mul(count)?)
                .ok()?;
        }
        let mut start = None;
        let mut cursor = 0;
        while let Some(mut hit) = hits.next() {
            if replacement.is_empty() {
                while hits.peek().is_some_and(|next| next.start == hit.end) {
                    hit.end = hits.next()?.end;
                }
            }
            let r = if pairs.remaining.is_empty() && pairs.active.is_empty() {
                hit
            } else {
                pairs.adjust(
                    hit,
                    replacement.is_empty(),
                    cursor..hits.peek().map_or(self.source.len_bytes(), |r| r.start),
                )
            };
            if r.end > self.source.len_bytes() {
                return None;
            }
            if start.is_none() {
                start = Some(r.start);
            } else {
                gaps.copy(cursor..r.start, &mut output)?;
            }
            pairs.write(&mut output, replacement)?;
            cursor = r.end;
        }
        Some(Replacement {
            range: start?..cursor,
            text: output,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kern_core::BlockIndex;

    fn run(source: &str, query: &str, replace: &str, expected: &str, count: usize) {
        let index = BlockIndex::interactive(source, false);
        let document = SearchDocument::build(&index, None, || false).unwrap();
        let results = document.search(query, || false).unwrap();
        assert_eq!(results.match_count(), count, "{source:?} {query:?}");
        let mut text = source.to_owned();
        if let Some(edit) = document.replacement(&results, replace, true) {
            text.replace_range(edit.range, &edit.text);
        }
        assert_eq!(text, expected, "{source:?} {query:?}");
    }

    #[test]
    fn replacements_respect_inline_pairs_and_leave_the_destination_hidden() {
        for (source, query, replace, expected, count) in [
            (
                "**Café** and [CAFE](cafe.md)",
                "cafe",
                "tea",
                "**tea** and [tea](cafe.md)",
                2,
            ),
            ("**Cafe\u{301}** [Café](d)", "cafe", "", " ", 2),
            (
                "before **a bold** word",
                "a bold word",
                "term",
                "before **term**",
                1,
            ),
            (
                "before **a bold** word",
                "before a",
                "make",
                "make **bold** word",
                1,
            ),
            ("see **a bold** word", "see a bold", "this", "this word", 1),
            ("[one](link) two", "one two", "item", "[item](link)", 1),
            ("[one](link) two", "link", "xxx", "[one](link) two", 0),
            ("*x **bold** end*", "bold", "hi", "*x **hi** end*", 1),
            ("**one two** last", "two last", "", "**one** ", 1),
            ("***bold***", "bold", "", "", 1),
            ("**aaa**", "a", "", "", 3),
            (r"\* and \*", "*", "!", "! and !", 2),
            ("$x^2$ and x", "x²", "y", "$y$ and x", 1),
            (
                "# heading\n\none\n\n[one](x)",
                "one",
                "long",
                "# heading\n\nlong\n\n[long](x)",
                2,
            ),
        ] {
            run(source, query, replace, expected, count);
        }
    }

    #[test]
    fn many_replacements_cross_rope_chunks_and_do_not_cascade() {
        for (unit, query, to, out) in [
            ("α.Café ", "cafe", "x", "α.x "),
            ("a.X ", "X", "XX", "a.XX "),
            ("**a** \n\n", "a", "b", "**b** \n\n"),
        ] {
            let n = 12_000;
            run(&unit.repeat(n), query, to, &out.repeat(n), n);
        }
    }

    #[test]
    fn cancelled_work_never_publishes_partial_results() {
        let index = BlockIndex::interactive(&"**text**\n\n".repeat(200), false);
        let mut calls = 0;
        assert!(SearchDocument::build(&index, None, || {
            calls += 1;
            calls == 50
        })
        .is_none());
        let doc = SearchDocument::build(&index, None, || false).unwrap();
        assert!(doc.search("text", || true).is_none());
    }
}
