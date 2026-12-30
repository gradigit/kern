//! Interactive layout pages for text that would otherwise allocate a full
//! glyph and caret map for one enormous Markdown construct. Literal source
//! views can pack short lines into pages as well.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Page {
    leaf: BlockKind,
    flags: u8,
}

impl Page {
    // Summary flags. Preserve the scanner's low bits across local edits.
    const LINE_LOCAL: u8 = 1 << 4;
    const NO_COMMENT_END: u8 = 1 << 5;

    pub(super) fn set_code_summary(&mut self, line_local: bool, no_comment_end: bool) {
        self.flags &= !(Self::LINE_LOCAL | Self::NO_COMMENT_END);
        if line_local {
            self.flags |= Self::LINE_LOCAL;
        }
        if no_comment_end {
            self.flags |= Self::NO_COMMENT_END;
        }
    }

    fn first(self) -> bool {
        self.flags & 1 != 0
    }
    fn last(self) -> bool {
        self.flags & 2 != 0
    }
    fn markup(self) -> bool {
        self.flags & 4 != 0
    }
}

impl Block {
    /// A paged code fragment ending in LF without any possible multiline
    /// syntax opener. Only meaningful when entering in a neutral state.
    pub fn code_lines_are_local(&self) -> bool {
        self.page.is_some_and(|p| p.flags & Page::LINE_LOCAL != 0)
    }

    /// A paged code fragment with no possible block comment terminator.
    pub fn code_comment_continues(&self) -> bool {
        self.page
            .is_some_and(|p| p.flags & Page::NO_COMMENT_END != 0)
    }

    /// Original Markdown leaf, independent of the shaping page budget.
    pub fn semantic_leaf(&self) -> BlockKind {
        self.page.map_or(self.leaf, |p| p.leaf)
    }
    /// Typography follows the logical Markdown construct.
    pub fn layout_leaf(&self) -> BlockKind {
        self.semantic_leaf()
    }

    /// Does this fragment include the logical block's opening?
    pub fn starts_block(&self) -> bool {
        self.page.map_or(true, Page::first)
    }
    /// Does this fragment include the logical block's end?
    pub fn ends_block(&self) -> bool {
        self.page.map_or(true, Page::last)
    }
    /// Whether the first character begins a real source line. A visual
    /// page boundary inside prose cannot start a new list or checkbox.
    pub fn starts_line(&self) -> bool {
        self.page.map_or(true, |p| p.flags & 8 == 0)
    }
    /// Could syntax elsewhere in a large block change this page's projection?
    pub fn shared_syntax(&self) -> bool {
        self.page.is_some_and(|p| {
            p.markup()
                || self.containers.is_some()
                || !matches!(
                    p.leaf,
                    BlockKind::Paragraph | BlockKind::SourceLine | BlockKind::IndentedCode
                )
        })
    }
}

pub(crate) fn has_markup(text: &str) -> bool {
    text.as_bytes().iter().any(|b| {
        matches!(
            *b,
            b'*' | b'_' | b'`' | b'[' | b']' | b'<' | b'~' | b'$' | b'\\'
        )
    })
}

// Parser offsets identify atomic widgets even inside links. Ask the broken
// reference callback to include possible images resolved elsewhere in the file.
fn atomic_ranges(buffer: &TextBuffer, chars: Range<usize>) -> Vec<Range<usize>> {
    use pulldown_cmark::{BrokenLink, CowStr, Event, Parser, Tag};
    let offset = buffer.char_to_byte(chars.start);
    let text = buffer.slice(chars);
    if !text.contains('$') && !text.contains("![") {
        return Vec::new();
    }
    let placeholder = |_: BrokenLink<'_>| Some((CowStr::from(""), CowStr::from("")));
    let parser =
        Parser::new_with_broken_link_callback(&text, crate::parser::GFM_OPTIONS, Some(placeholder));
    let mut ranges: Vec<Range<usize>> = Vec::new();
    for (event, range) in parser.into_offset_iter() {
        if matches!(
            event,
            Event::Start(Tag::Image { .. }) | Event::InlineMath(_) | Event::DisplayMath(_)
        ) {
            let boundary = |at, forward| {
                buffer.byte_to_char(buffer.grapheme_boundary(offset + at, forward, true))
            };
            let span = boundary(range.start, false)..boundary(range.end, true);
            if let Some(last) = ranges.last_mut().filter(|r| r.end > span.start) {
                last.end = last.end.max(span.end);
            } else {
                ranges.push(span);
            }
        }
    }
    ranges
}

#[derive(Clone, Debug)]
pub(super) struct Group {
    blocks: Range<usize>,
    syntax: OnceLock<std::sync::Arc<crate::InlineParse>>,
    claims: OnceLock<std::sync::Arc<[crate::decoration::Claim]>>,
}

impl BlockIndex {
    /// Block indices sharing this logical Markdown construct.
    pub fn logical_blocks(&self, at: usize) -> Range<usize> {
        if self.blocks.get(at).is_some_and(Block::shared_syntax) {
            return self.page_group(at).blocks.clone();
        }
        self.scan_group(at)
    }
    fn scan_group(&self, at: usize) -> Range<usize> {
        let Some(block) = self.blocks.get(at) else {
            return 0..0;
        };
        if block.page.is_none() {
            return at..at + 1;
        }
        let mut first = at;
        while first > 0 && !self.blocks[first].starts_block() {
            first -= 1;
        }
        let mut last = at;
        while last + 1 < self.blocks.len() && !self.blocks[last].ends_block() {
            last += 1;
        }
        first..last + 1
    }

    /// Keep already parsed syntax for complete logical blocks. Copy only
    /// shared handles, never force a parse or copy the inline tree.
    pub(super) fn section_groups(
        &self,
        positions: Range<usize>,
        base: usize,
    ) -> OnceLock<Vec<Group>> {
        let Some(groups) = self.page_groups.get() else {
            return OnceLock::new();
        };
        let from = groups.partition_point(|g| g.blocks.start < positions.start);
        groups[from..]
            .iter()
            .take_while(|g| g.blocks.end <= positions.end)
            .map(|g| Group {
                blocks: g.blocks.start - base..g.blocks.end - base,
                syntax: g.syntax.clone(),
                claims: g.claims.clone(),
            })
            .collect::<Vec<_>>()
            .into()
    }

    fn page_group(&self, at: usize) -> &Group {
        let groups = self.page_groups.get_or_init(|| {
            let mut groups = Vec::new();
            for (n, block) in self.blocks.iter().enumerate() {
                if block.starts_block() && block.shared_syntax() {
                    groups.push(Group {
                        blocks: self.scan_group(n),
                        syntax: OnceLock::new(),
                        claims: OnceLock::new(),
                    });
                }
            }
            groups
        });
        &groups[groups.partition_point(|g| g.blocks.end <= at)]
    }

    pub(crate) fn page_claims(
        &self,
        at: usize,
        build: impl FnOnce(Range<usize>) -> Vec<crate::decoration::Claim>,
    ) -> &[crate::decoration::Claim] {
        let group = self.page_group(at);
        group.claims.get_or_init(|| {
            let start = self.blocks[group.blocks.start].range.start;
            let last = self.blocks[group.blocks.end - 1].range.end;
            build(start..last).into()
        })
    }

    /// Inline delimiter matching is a property of the whole paragraph.
    /// Parse once on demand and pass just the overlapping nodes to layout.
    pub(crate) fn page_tree(&self, at: usize, definitions: &DefinitionMap) -> crate::InlineParse {
        let Some(tree) = self.shared_inline_tree(at, definitions) else {
            return Default::default();
        };
        tree.for_page(self.block_byte_range(at).expect("live page"))
    }

    /// Entire inline tree of a paged Markdown construct. Edits need both
    /// ends of a pair even when only a sliver of its body is visible.
    pub fn shared_inline_tree(
        &self,
        at: usize,
        definitions: &DefinitionMap,
    ) -> Option<&crate::InlineParse> {
        if !self.blocks.get(at)?.page.is_some_and(Page::markup) {
            return None;
        }
        let group = self.page_group(at);
        let tree = group.syntax.get_or_init(|| {
            let start = self.blocks[group.blocks.start].range.start;
            let last = self.blocks[group.blocks.end - 1].range.end;
            let text = self.buffer.slice(start..last);
            let byte = self.buffer.char_to_byte(start);
            std::sync::Arc::new(if self.blocks[at].semantic_leaf() == BlockKind::Table {
                crate::inline::parse_table_tree(&text, byte, definitions, &mut Vec::new())
            } else {
                crate::parse_inline_tree_in_block_with(&text, byte, definitions)
            })
        });
        Some(tree)
    }

    /// Keep the other pages' boundaries and hashes for an edit that
    /// provably cannot change the surrounding block structure. This is
    /// deliberately conservative. A possible fence marker, split grapheme,
    /// structural edit or overfull page takes the normal scanner.
    pub(super) fn try_page_edit(
        &mut self,
        chars: Range<usize>,
        bytes: Range<usize>,
        removed: &str,
        replacement: &str,
        delta: isize,
    ) -> bool {
        let at = self
            .blocks
            .partition_point(|b| b.range.start <= chars.start)
            .saturating_sub(1);
        let Some(block) = self.blocks.get(at) else {
            return false;
        };
        let Some(page) = block.page else { return false };
        if chars.start < block.range.start || chars.end > block.range.end {
            return false;
        }
        let new_end = block.range.end.saturating_add_signed(delta);
        if new_end <= block.range.start || new_end - block.range.start > 2 * PAGE_CHARS {
            return false;
        }
        // Deleting across the large-block threshold must restore full
        // Markdown. Usually only a handful of neighbors need inspecting.
        if self.source_mode {
            if self.buffer.len_chars().saturating_add_signed(delta) <= LITERAL_THRESHOLD {
                return false;
            }
        } else if delta < 0 {
            let mut len = new_end - block.range.start;
            let mut left = at;
            let mut right = at;
            while len <= LITERAL_THRESHOLD && self.blocks[left].page.is_some_and(|p| !p.first()) {
                left -= 1;
                len += self.blocks[left].range.len();
            }
            while len <= LITERAL_THRESHOLD && self.blocks[right].page.is_some_and(|p| !p.last()) {
                right += 1;
                len += self.blocks[right].range.len();
            }
            if len <= LITERAL_THRESHOLD {
                return false;
            }
        }

        let fence_line = if self.source_mode {
            None
        } else if page.leaf == BlockKind::FencedCode && block.container_path().is_empty() {
            let line = self.buffer.char_to_line(chars.start);
            let start = self.buffer.line_to_char(line).unwrap_or(0);
            if page.first() && start == block.range.start || start >= block.range.end {
                return false;
            }
            // The opening line itself can extend over more than one page.
            if start < block.range.start {
                return false;
            }
            Some(start)
        } else if page.leaf == BlockKind::Table
            && !page.markup()
            && block.container_path().is_empty()
            && !has_markup(replacement)
            && !removed.contains(['\n', '\r', '|'])
            && !replacement.contains(['\n', '\r', '|'])
        {
            let line = self.buffer.char_to_line(chars.start);
            let start = self.buffer.line_to_char(line).unwrap_or(0);
            // The header and its rule determine all column positions.
            // An edit after a body row's first pipe cannot start a block.
            if (page.first() && line < self.buffer.char_to_line(block.range.start) + 2)
                || chars.start <= start
                || start < block.range.start
                || self.buffer.char_at(start) != Some('|')
            {
                return false;
            }
            None
        } else if block.leaf == BlockKind::TextPage
            && !page.markup()
            && page.leaf == BlockKind::Paragraph
            && !has_markup(replacement)
            && block.container_path().is_empty()
            && self.buffer.len_lines() == 1
            && !replacement.contains(['\r', '\n'])
            && self.buffer.char_at(0).is_some_and(char::is_alphabetic)
        {
            // Top-level single-line prose. Check the new first character below.
            None
        } else {
            return false;
        };

        let Some(updated) = self.buffer.replace_byte_range_copy(bytes, replacement) else {
            return false;
        };
        if let Some(start) = fence_line {
            // A closer needs a leading run of at least three marker bytes
            // following at most three spaces. Neither line may be a closer.
            // Check each line touched by a split or a join too, including
            // the suffix brought onto the last line of the replacement.
            let possible = |text: &TextBuffer, through: usize| {
                let span = text.slice(start..(through + 7).min(text.len_chars()));
                let mut offset = start;
                span.split_inclusive('\n').any(|line| {
                    let relevant = offset <= through;
                    offset += line.chars().count();
                    let head = line.trim_start_matches(' ');
                    relevant && (head.starts_with("```") || head.starts_with("~~~"))
                })
            };
            if possible(&self.buffer, chars.end)
                || possible(&updated, chars.end.saturating_add_signed(delta))
            {
                return false;
            }
        } else if !self.source_mode
            && chars.start == 0
            && !updated.char_at(0).is_some_and(char::is_alphabetic)
        {
            return false;
        }
        // A page beginning inside a physical line has different prefix
        // rules. Rescan if a split or join changed this for our neighbor.
        if (removed.contains('\n') || replacement.contains('\n'))
            && chars.end == block.range.end
            && (self.buffer.char_at(chars.end - 1) == Some('\n'))
                != (updated.char_at(new_end - 1) == Some('\n'))
        {
            return false;
        }
        for offset in [block.range.start, new_end] {
            let byte = updated.char_to_byte(offset);
            if updated.grapheme_boundary(byte, true, true) != byte {
                return false;
            }
        }
        let block = &mut self.blocks[at];
        block.range.end = new_end;
        summarize(&updated, std::slice::from_mut(block));
        self.buffer = updated;
        if delta != 0 {
            for block in &mut self.blocks[at + 1..] {
                block.range.start = block.range.start.saturating_add_signed(delta);
                block.range.end = block.range.end.saturating_add_signed(delta);
            }
        }
        self.definition_context_changed = false;
        self.last_reparse = Some(at..at + 1);
        true
    }
    /// A large literal view has no Markdown parser state to recover. Replace
    /// the touched pages and one neighbor on each side. Expand farther only
    /// if the edit changed an outer grapheme boundary.
    pub(super) fn repage_source(&mut self, chars: Range<usize>, replacement: &str, delta: isize) {
        let old_len = self.buffer.len_chars();
        self.buffer.discard(chars.clone());
        self.buffer.insert(chars.start, replacement);
        let new_len = self.buffer.len_chars();
        self.definition_context_changed = false;
        if old_len <= LITERAL_THRESHOLD || new_len <= LITERAL_THRESHOLD {
            (self.blocks, self.convergeable, self.checkpoints) =
                scan_document(&self.buffer, true, true);
            self.next_id = self.blocks.len() as u64;
            self.last_reparse = Some(0..self.blocks.len());
            return;
        }
        let mut left = self
            .blocks
            .partition_point(|b| b.range.end <= chars.start)
            .saturating_sub(1);
        let mut right = (self.blocks.partition_point(|b| b.range.start <= chars.end) + 1)
            .min(self.blocks.len() - 1);
        let boundary = |at| {
            let pos = self.buffer.char_to_byte(at);
            self.buffer.grapheme_boundary(pos, true, true) == pos
        };
        while left > 0 && !boundary(self.blocks[left].range.start) {
            left -= 1;
        }
        while right + 1 < self.blocks.len()
            && !boundary(self.blocks[right].range.end.saturating_add_signed(delta))
        {
            right += 1;
        }
        let start = self.blocks[left].range.start;
        let end = self.blocks[right].range.end.saturating_add_signed(delta);
        let mut scanner = Scanner::resume(&self.buffer, Vec::new(), self.next_id);
        scanner.emit_source_pages(start..end);
        let changed_end = left + scanner.blocks.len();
        self.next_id = scanner.next_id;
        self.blocks.splice(left..=right, scanner.blocks);
        self.convergeable.splice(left..=right, scanner.convergeable);
        self.checkpoints.splice(left..=right, scanner.checkpoints);
        if delta != 0 {
            for block in &mut self.blocks[changed_end..] {
                block.range.start = block.range.start.saturating_add_signed(delta);
                block.range.end = block.range.end.saturating_add_signed(delta);
            }
        }
        self.last_reparse = Some(left..changed_end);
    }
}

// Bound the largest shaping job independently of document block count.
// Large Markdown constructs remain single units in the strict parser.
pub(super) const LITERAL_THRESHOLD: usize = 32 * 1024;
const PAGE_CHARS: usize = 2048;

fn page_end(buffer: &TextBuffer, start: usize, end: usize) -> usize {
    if end - start <= PAGE_CHARS {
        return end;
    }
    let target = start + PAGE_CHARS;
    let boundary = buffer.line_start_at(target);
    if boundary > start {
        return boundary;
    }
    // For a line wider than a page, prefer the last space near the
    // boundary. Splitting a grapheme, including CRLF, is never legal.
    let tail = buffer.slice(target - 96..target);
    let back = tail
        .chars()
        .rev()
        .position(char::is_whitespace)
        .unwrap_or(0);
    let at = buffer.char_to_byte(target - back);
    let next = buffer.grapheme_boundary(at, true, true);
    let mut split = buffer.byte_to_char(next).min(end);
    // Keep a line terminator with the text that precedes it.
    if split < end {
        let line = buffer.char_to_line(target);
        if let Some(line_end) = buffer.line_to_char(line + 1) {
            if line_end <= split + 2
                && line_end <= end
                && buffer.line_range(line).is_some_and(|r| r.end == split)
            {
                split = line_end;
            }
        }
    }
    split
}

// Preserve a rendered break as a single caret step. Inspect only the
// seam, without building a second copy or a per-tag index of a large
// paragraph. Move the cut before a possible tag, including any escape.
fn break_boundary(buffer: &TextBuffer, start: usize, cut: usize, end: usize) -> usize {
    let Some(next) = buffer.char_at(cut) else {
        return cut;
    };
    let space = |c: char| c.is_whitespace() && !matches!(c, '\n' | '\r');
    if !(space(next)
        || matches!(
            next,
            'b' | 'B' | 'r' | 'R' | '/' | '>' | '<' | '\\' | '\n' | '\r'
        ))
    {
        return cut;
    }
    let offset = buffer.char_to_byte(cut);
    let mut left = buffer
        .chars_from_byte(offset, false)
        .take(cut - start)
        .peekable();
    let mut at = cut;
    while left.next_if(|&c| space(c)).is_some() {
        at -= 1;
    }
    let spaces = cut - at;
    if left.next_if_eq(&'/').is_some() {
        at -= 1;
        while left.next_if(|&c| space(c)).is_some() {
            at -= 1;
        }
    }
    if left.next_if(|c| c.eq_ignore_ascii_case(&'r')).is_some() {
        at -= 1;
    }
    if left.next_if(|c| c.eq_ignore_ascii_case(&'b')).is_some() {
        at -= 1;
    }
    if left.next_if_eq(&'<').is_some() {
        at -= 1;
        while left.next_if_eq(&'\\').is_some() {
            at -= 1;
        }
        if at > start {
            return at;
        }
        // An unusually long form with spaces may occupy an entire page.
        let mut right = buffer
            .chars_from_byte(offset, true)
            .take(end - cut)
            .peekable();
        let mut tail = cut;
        while right.next_if(|&c| space(c) || c == '/').is_some() {
            tail += 1;
        }
        if right.next() == Some('>') {
            return tail + 1;
        }
    } else if spaces > 0 && spaces < cut - start && (space(next) || matches!(next, '\r' | '\n')) {
        // Only inspect the suffix on the first page of a whitespace
        // run. A huge gap between two words must remain linear to scan.
        let mut right = buffer
            .chars_from_byte(offset, true)
            .take(end - cut)
            .peekable();
        let mut tail = cut;
        while right.next_if(|&c| space(c) || c == '\r').is_some() {
            tail += 1;
        }
        if right.next() == Some('\n') {
            return tail + 1;
        }
    } else if matches!(next, '\\' | '<' | '\n' | '\r') && buffer.char_at(cut - 1) == Some('\\') {
        let count = buffer
            .chars_from_byte(offset, false)
            .take(cut - start)
            .take_while(|&c| c == '\\')
            .count();
        if cut - count > start {
            return cut - count;
        }
    }
    cut
}

impl Scanner<'_> {
    pub(super) fn emit_source_pages(&mut self, region: Range<usize>) {
        let id = self.next_id;
        self.next_id += 1;
        self.emit_pages(Builder {
            id,
            kind: BlockKind::SourceLine,
            leaf: BlockKind::SourceLine,
            start: region.start,
            end: region.end,
            containers: None,
            convergeable: region.start == 0,
            resume: None,
        });
        summarize(self.buffer, &mut self.blocks);
    }

    // Split only after the scanner has recognized the complete construct.
    // An interior page is never a valid place to resume Markdown parsing.
    // Only its first page can inherit the scanner's original checkpoint.
    pub(super) fn emit_pages(&mut self, mut current: Builder) {
        let kind = match current.leaf {
            BlockKind::FencedCode | BlockKind::IndentedCode | BlockKind::SourceLine => {
                BlockKind::CodePage
            }
            _ => BlockKind::TextPage,
        };
        let mut first = true;
        let mut start = current.start;
        let mut markup = false;
        let mut atomic = false;
        if kind == BlockKind::TextPage {
            let mut reader = BlockReader::new(self.buffer, start);
            reader.until(current.end, |part| {
                markup |= has_markup(part);
                atomic |= part.contains(['!', '$']);
            });
        }
        let may_break = kind == BlockKind::TextPage && (markup || self.buffer.len_lines() > 1);
        let objects = if atomic {
            atomic_ranges(self.buffer, start..current.end)
        } else {
            Vec::new()
        };
        while start < current.end {
            let mut end = page_end(self.buffer, start, current.end);
            // Keep complete table rows on each page, including the header
            // and delimiter pair. Retain the ordinary shaping budget for a
            // pathological single row longer than the paging threshold.
            if current.leaf == BlockKind::Table && end < current.end {
                let line = self.buffer.char_to_line(end);
                let next_line = if self.buffer.line_to_char(line) == Some(end) {
                    line
                } else {
                    line + 1
                };
                let min_line = if first {
                    self.buffer.char_to_line(start) + 2
                } else {
                    0
                };
                let limit = self
                    .buffer
                    .line_to_char(next_line.max(min_line))
                    .unwrap_or(current.end)
                    .min(current.end);
                if limit - start <= LITERAL_THRESHOLD {
                    end = limit;
                }
            }
            if may_break && end < current.end && self.buffer.char_at(end - 1) != Some('\n') {
                let boundary = break_boundary(self.buffer, start, end, current.end);
                if boundary != end {
                    // An adjacent Prepend or combining character can
                    // join the tag delimiter to another grapheme.
                    let byte = self.buffer.char_to_byte(boundary);
                    let next = self.buffer.grapheme_boundary(byte, boundary > end, true);
                    let adjusted = self.buffer.byte_to_char(next);
                    if adjusted > start {
                        end = adjusted.min(current.end);
                    }
                }
            }
            // Atomic images and math must be measured and painted just once.
            let next = objects.partition_point(|obj| obj.end <= end);
            if let Some(obj) = objects.get(next).filter(|obj| obj.start < end) {
                end = if obj.start > start {
                    obj.start
                } else {
                    obj.end
                };
            }
            let id = if first {
                current.id
            } else {
                self.next_id += 1;
                self.next_id - 1
            };
            self.emit_block(
                Builder {
                    id,
                    kind,
                    leaf: kind,
                    start,
                    end,
                    containers: current.containers.clone(),
                    convergeable: first && current.convergeable && current.containers.is_none(),
                    resume: current.resume.take(),
                },
                Some(Page {
                    leaf: current.leaf,
                    flags: u8::from(first)
                        | (u8::from(end == current.end) << 1)
                        | (u8::from(markup) << 2)
                        | (u8::from(!first && self.buffer.char_at(start - 1) != Some('\n')) << 3),
                }),
            );
            start = end;
            first = false;
        }
    }
}
