//! Compose a single source edit from any number of visible matches.
//! Both the search result cursor and the syntax cursor only go forward.
use super::{Markers, SearchDocument, Sections};
use crate::{FindState, Replacement};
use kern_core::{InlineKind, InlineParse, TextBuffer};
use std::{cmp::Reverse, ops::Range};

#[derive(Debug, PartialEq)]
pub(super) struct Markup {
    pub(super) outer: Range<usize>,
    pub(super) body: Range<usize>,
    pub(super) escape: bool,
    pub(super) flanking: bool,
}

impl Markup {
    pub(super) fn extend(out: &mut Markers, tree: &InlineParse, scratch: &mut Vec<Self>) {
        scratch.clear();
        for node in &tree.nodes {
            if node.kind == InlineKind::Image {
                continue;
            }
            if let Some(body) = node.body_range(&tree.nodes) {
                scratch.push(Self {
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
        scratch.sort_unstable_by_key(|n| (n.outer.start, Reverse(n.outer.end)));
        for p in scratch {
            out.push(p);
        }
    }
}

struct Pairs<'a, I: Iterator<Item = Markup>> {
    source: &'a TextBuffer,
    remaining: std::iter::Peekable<I>,
    active: Vec<Markup>,
    close: Vec<Range<usize>>,
    open: Vec<Range<usize>>,
}

impl<I: Iterator<Item = Markup>> Pairs<'_, I> {
    fn adjust(
        &mut self,
        mut range: Range<usize>,
        delete: bool,
        bounds: Range<usize>,
    ) -> Range<usize> {
        self.close.clear();
        self.open.clear();
        self.active.retain(|p| p.outer.end > range.start);
        while let Some(pair) = self.remaining.peek() {
            if pair.outer.start >= range.end {
                break;
            }
            let pair = self.remaining.next().unwrap();
            if pair.outer.end > range.start {
                self.active.push(pair);
            }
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
        let mut hits = (first..)
            .zip(results.matches.iter_from(first).take(count))
            .peekable();
        let partial = &results.matches.partial;
        let mut partial = partial[partial.partition_point(|p| p.rank < first)..]
            .iter()
            .peekable();
        let mut offsets = Vec::new();
        let mut patch = String::new();
        let mut pairs = Pairs {
            source: &self.source,
            remaining: self.visible.iter().flat_map(Sections::markup).peekable(),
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
        while let Some((rank, mut hit)) = hits.next() {
            let mut identity = false;
            let replacement = if partial.peek().is_some_and(|p| p.rank == rank) {
                let first = partial.next()?;
                let start = first.left.start;
                let mut end = first.right.end;
                offsets.clear();
                offsets.push(first.left.end - start..first.right.start - start);
                // Several visible matches can belong to the same original
                // command. Rebuild that command once, in display order.
                while hits.peek().is_some_and(|(_, next)| next.start < hit.end) {
                    let (rank, next) = hits.next()?;
                    let part = partial.next().filter(|p| p.rank == rank)?;
                    offsets.push(part.left.end - start..part.right.start - start);
                    hit.end = next.end;
                    end = part.right.end;
                }
                let text = self.visible.as_ref()?.text(start..end)?;
                let display = text.as_ref();
                let raw = self.source.slice_bytes(hit.clone())?;
                if offsets.iter().all(|r| &display[r.clone()] == replacement) {
                    identity = true;
                    patch.clear();
                    patch.push_str(&raw);
                } else {
                    let mapped = kern_core::math::command_edits(&raw, display, &offsets);
                    let (body, ranges) = if let Some(ref mapped) = mapped {
                        (raw.as_str(), mapped)
                    } else {
                        (display, &offsets)
                    };
                    patch.clear();
                    let mut pos = 0;
                    for span in ranges {
                        patch.push_str(body.get(pos..span.start)?);
                        patch.push_str(replacement);
                        pos = span.end;
                    }
                    patch.push_str(body.get(pos..)?);
                }
                patch.as_str()
            } else {
                if replacement.is_empty() {
                    while hits.peek().is_some_and(|(rank, next)| {
                        next.start == hit.end && !partial.peek().is_some_and(|p| p.rank == *rank)
                    }) {
                        hit.end = hits.next()?.1.end;
                    }
                }
                replacement
            };
            let r = if identity {
                pairs.close.clear();
                pairs.open.clear();
                hit
            } else if pairs.remaining.peek().is_none() && pairs.active.is_empty() {
                hit
            } else {
                pairs.adjust(
                    hit,
                    replacement.is_empty(),
                    cursor
                        ..hits
                            .peek()
                            .map_or(self.source.len_bytes(), |(_, r)| r.start),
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
    fn partial_formula_edits_do_not_swallow_other_operands() {
        for (source, query, replace, expected, count) in [
            ("$x^2 + y^2$", "y", "z", "$x^2 + z^2$", 1),
            ("$x^2$", "x²", "x²", "$x^2$", 1),
            (r"$\alpha$", "α", "α", r"$\alpha$", 1),
            ("one **two**", "one two", "one two", "one **two**", 1),
            (
                "a **blue** bird",
                "a blue bird",
                "a blue bird",
                "a **blue** bird",
                1,
            ),
            ("$x^2 + y^2$", "²", "^3", "$x^3 + y^3$", 2),
            (r"$\alpha + x^2$", "α", "a", "$a + x^2$", 1),
            (r"$\frac{x}{x} + x$", "x", "p", r"$\frac{p}{p} + p$", 3),
            (r"$\frac{a}{b} + x^2$", "⁄", "+", "$(a)+(b) + x^2$", 1),
            (r"$\frac{x}{y} + x^2$", "(y) + x", "b", "$(x)⁄b^2$", 1),
            (
                r"$\frac{\sqrt{ x }}{\frac{\alpha x}{x}}$",
                "x",
                "y",
                r"$\frac{\sqrt{ y }}{\frac{\alpha y}{y}}$",
                3,
            ),
            (
                r"$\sqrt[3]{a  +  \frac{\mathbf{xy}}{xy}}$",
                "xy",
                "z",
                r"$\sqrt[3]{a  +  \frac{\mathbf{z}}{z}}$",
                2,
            ),
            (r"$\frac{a}{bc}$", "bc", "d", r"$\frac{a}{d}$", 1),
            (r"$\sqrt{x+z} + x^2$", "x", "y", r"$\sqrt{y+z} + y^2$", 2),
            (
                r"$\mathbf{x} \quad \text{seven x}$",
                "x",
                "y",
                r"$\mathbf{y} \quad \text{seven y}$",
                2,
            ),
            (r"$\frac{x}{1}+\alpha$", "(x)⁄(1)", "", r"$+\alpha$", 1),
            (r"$x^{12} + y^2$", "¹", "³", "$x³² + y^2$", 1),
            (
                r"start $x^2 + y^2$ end",
                "start x²",
                "z",
                "z$ + y^2$ end",
                1,
            ),
        ] {
            run(source, query, replace, expected, count);
        }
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
