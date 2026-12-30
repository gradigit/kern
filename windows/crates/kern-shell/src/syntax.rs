//! Native fenced-code coloring. Cache tokens for recently visible pages
//! and only lexical state at the boundaries of a long listing. All offsets
//! use the original UTF-8, including hidden list and quote prefixes.
use std::collections::VecDeque;
use std::ops::Range;

use crate::paint::Style;
use crate::theme::Role;
use kern_core::block_index::CodeFence;
use kern_core::BlockIndex;

mod language;
mod lexer;
use language::Language;
use lexer::Mode;

#[derive(Debug)]
struct Page {
    block: usize,
    spans: Vec<(Range<usize>, Role)>,
}

#[derive(Debug)]
struct Listing {
    first: usize,
    fence: CodeFence,
    lang: Language,
    body: usize,
    // Outgoing mode of each processed page, in order.
    ends: Vec<Mode>,
}

impl Listing {
    fn read(index: &BlockIndex, first: usize, visible: Option<(usize, &str)>) -> Option<Self> {
        let block = &index.blocks()[first];
        let buffer = index.text_buffer();
        let owned;
        let (line, body) = if let Some((base, (line, _))) =
            visible.and_then(|(base, text)| text.split_once('\n').map(|parts| (base, parts)))
        {
            (line, base + line.len() + 1)
        } else {
            if block.ends_block() {
                return None;
            }
            // A direct jump can land thousands of pages from the opener.
            // Only collect the first physical line, never the first page.
            let line = buffer.char_to_line(block.range.start);
            owned = buffer.line(line)?;
            (
                &owned[..],
                buffer.char_to_byte(buffer.line_to_char(line + 1)?),
            )
        };
        let (fence, tag) = CodeFence::parse(line, block.container_path())?;
        Some(Self {
            first,
            fence,
            lang: Language::named(tag)?,
            body,
            ends: Vec::new(),
        })
    }

    fn color(&mut self, index: &BlockIndex, page: &mut Page, base: usize, source: &str) {
        let relative = page.block - self.first;
        while self.ends.len() < relative {
            let mut mode = self.ends.last().copied().unwrap_or_default();
            let next = self.first + self.ends.len();
            let block = &index.blocks()[next];
            if (mode == Mode::Plain && block.code_lines_are_local())
                || (mode == Mode::Comment && block.code_comment_continues())
            {
                self.ends.push(mode);
                continue;
            }
            // Read adjacent ambiguous pages in a single forward rope walk.
            // Stop at the next known boundary without collecting its text.
            index.visit_block_sources(next..page.block, |position, begin, _, text| {
                let start = self.body.saturating_sub(begin).min(text.len());
                mode = mode.advance(self.lang, &text[start..]);
                self.ends.push(mode);
                let after = &index.blocks()[position + 1];
                !(mode == Mode::Plain && after.code_lines_are_local()
                    || mode == Mode::Comment && after.code_comment_continues())
            });
        }
        let mode = relative
            .checked_sub(1)
            .map_or(Mode::Plain, |n| self.ends[n]);
        let block = &index.blocks()[page.block];
        let start = self.body.saturating_sub(base).min(source.len());
        let mut end = source.len();
        if block.ends_block() {
            let rest = &source[start..];
            let rest = rest.strip_suffix('\n').unwrap_or(rest);
            let tail = rest.rsplit_once('\n').map_or(rest, |(_, tail)| tail);
            let last = start + rest.len() - tail.len();
            if (last > 0 || block.starts_line())
                && self
                    .fence
                    .closes(tail, index.blocks()[self.first].container_path())
            {
                end = last;
            }
        }
        let mode = lexer::scan(
            self.lang,
            &source[start..end],
            mode,
            |r, role| {
                page.spans.push((start + r.start..start + r.end, role));
            },
            true,
        );
        if !block.ends_block() && relative == self.ends.len() {
            self.ends.push(mode);
        }
    }
}

const MAX_PAGES: usize = 32;
const MAX_TOKENS: usize = 16 * 1024;

#[derive(Debug, Default)]
pub(crate) struct Highlight {
    stamp: (u64, u64, bool),
    pages: VecDeque<Page>,
    listing: Option<Listing>,
    cursor: usize,
}

impl Highlight {
    pub fn begin(&mut self, generation: u64, index: &BlockIndex) {
        let next = (generation, index.revision(), index.is_source());
        if self.stamp == next {
            return;
        }
        // The index guarantees that the prefix preceding its last
        // reparse is identical, including page breaks. A replacement
        // document, projection switch or multiple edits invalidate all.
        let keep = index
            .last_reparse_range()
            .filter(|_| {
                self.stamp.0 == generation
                    && self.stamp.1.checked_add(1) == Some(next.1)
                    && self.stamp.2 == next.2
            })
            .map_or(0, |r| r.start);
        self.pages.retain(|p| p.block < keep);
        self.cursor = 0;
        if let Some(listing) = &mut self.listing {
            if listing.first >= keep {
                self.listing = None;
            } else {
                listing.ends.truncate(keep - listing.first);
            }
        }
        self.stamp = next;
    }

    pub fn for_fragment(&mut self, index: &BlockIndex, block: usize, base: usize, source: &str) {
        if self.pages.front().is_some_and(|p| p.block == block) {
            return;
        }
        self.cursor = 0;
        if let Some(i) = self.pages.iter().position(|p| p.block == block) {
            let page = self.pages.remove(i).unwrap();
            self.pages.push_front(page);
            return;
        }
        let mut page = if self.pages.len() == MAX_PAGES {
            self.pages.pop_back().unwrap()
        } else {
            Page {
                block,
                spans: Vec::new(),
            }
        };
        page.block = block;
        page.spans.clear();
        let b = &index.blocks()[block];
        if b.starts_block() && b.ends_block() {
            if let Some(mut listing) = Listing::read(index, block, Some((base, source))) {
                listing.color(index, &mut page, base, source);
            }
        } else {
            let first = index.logical_blocks(block).start;
            if self.listing.as_ref().is_none_or(|l| l.first != first) {
                self.listing =
                    Listing::read(index, first, (first == block).then_some((base, source)));
            }
            if let Some(listing) = &mut self.listing {
                listing.color(index, &mut page, base, source);
            }
        }
        // One very dense visible page can exceed the budget on its own.
        let mut cost = page.spans.capacity();
        let keep = self
            .pages
            .iter()
            .take_while(|p| {
                cost += p.spans.capacity();
                cost <= MAX_TOKENS
            })
            .count();
        self.pages.truncate(keep);
        self.pages.push_front(page);
    }

    /// Style and exclusive end offset. Walking adjacent spans is constant
    /// time, and distant jumps, including backwards, use binary search.
    pub fn span(&mut self, offset: usize, end: usize, fallback: Style) -> (Style, usize) {
        let spans = &self.pages[0].spans;
        let mut at = self.cursor;
        if spans.get(at).is_some_and(|(s, _)| s.end <= offset) {
            at += 1;
        }
        if (at > 0 && spans[at - 1].0.end > offset)
            || spans.get(at).is_some_and(|(s, _)| s.end <= offset)
        {
            at = spans.partition_point(|(s, _)| s.end <= offset);
        }
        self.cursor = at;
        match spans.get(at) {
            Some((s, role)) if s.start <= offset => (Style::Syntax(*role), end.min(s.end)),
            Some((s, _)) => (fallback, end.min(s.start)),
            None => (fallback, end),
        }
    }
}

#[cfg(test)]
mod continuation_tests;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn spans_are_ordered_utf8_ranges_and_ignore_comment_markers_in_strings() {
        for (lang, example, literal, comment) in [
            (
                "rust",
                "let msg = \"// 한글\"; // after",
                "\"// 한글\"",
                "// after",
            ),
            (
                "typescript",
                "const msg = 'é'; /* A\nB */",
                "'é'",
                "/* A\nB */",
            ),
            (
                "py",
                "x = \"\"\"#a\nb\"\"\" # rest",
                "\"\"\"#a\nb\"\"\"",
                "# rest",
            ),
            ("SQL", "SELECT '日本語' -- x", "'日本語'", "-- x"),
            ("yaml", "item: \"hello\" # hi", "\"hello\"", "# hi"),
            (
                "html",
                "<a title=\"hi\">메모</a><!-- x -->",
                "\"hi\"",
                "<!-- x -->",
            ),
        ] {
            let s = format!("```{lang}\n{example}\n```");
            let mut syntax = Highlight::default();
            let index = BlockIndex::new(&s);
            syntax.for_fragment(&index, 0, 0, &s);
            let mut last = 0;
            for (range, _) in &syntax.pages[0].spans {
                assert!(range.start >= last && !s[range.clone()].is_empty());
                last = range.end;
            }
            for (word, role) in [(literal, Role::Code), (comment, Role::Marker)] {
                assert!(
                    syntax.pages[0]
                        .spans
                        .iter()
                        .any(|(r, k)| *k == role && &s[r.clone()] == word),
                    "{lang}: {word:?}"
                );
            }
        }
    }
}
