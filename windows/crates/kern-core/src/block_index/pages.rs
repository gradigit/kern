//! Interactive layout pages for text that would otherwise allocate a full
//! glyph and caret map for one enormous Markdown construct. Literal source
//! views can pack short lines into pages as well.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Page {
    first: bool,
    last: bool,
    top_level_fence: bool,
}

impl BlockIndex {
    /// Keep the other pages' boundaries and hashes for an edit that
    /// provably cannot change the surrounding block structure. This is
    /// deliberately conservative. A possible fence marker, newline, split
    /// grapheme, structural edit or overfull page takes the normal scanner.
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
        if chars.start < block.range.start
            || chars.end > block.range.end
            || (!self.source_mode
                && (removed.contains(['\r', '\n']) || replacement.contains(['\r', '\n'])))
        {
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
            while len <= LITERAL_THRESHOLD && self.blocks[left].page.is_some_and(|p| !p.first) {
                left -= 1;
                len += self.blocks[left].range.len();
            }
            while len <= LITERAL_THRESHOLD && self.blocks[right].page.is_some_and(|p| !p.last) {
                right += 1;
                len += self.blocks[right].range.len();
            }
            if len <= LITERAL_THRESHOLD {
                return false;
            }
        }

        let fence_line = if self.source_mode {
            None
        } else if page.top_level_fence {
            let line = self.buffer.char_to_line(chars.start);
            let start = self.buffer.line_to_char(line).unwrap_or(0);
            if page.first && start == block.range.start || start >= block.range.end {
                return false;
            }
            // The opening line itself can extend over more than one page.
            if start < block.range.start {
                return false;
            }
            Some(start)
        } else if block.leaf == BlockKind::TextPage
            && self.buffer.len_lines() == 1
            && chars.start > 0
            && self.buffer.char_at(0).is_some_and(char::is_alphabetic)
        {
            // Top-level single-line prose with an unchanged non-marker start.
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
            let possible = |text: &TextBuffer| {
                let head = text.slice(start..(start + 7).min(text.len_chars()));
                let head = head.trim_start_matches([' ', '\t']);
                head.starts_with("```") || head.starts_with("~~~")
            };
            if possible(&self.buffer) || possible(&updated) {
                return false;
            }
        }
        for offset in [block.range.start, new_end] {
            let byte = updated.char_to_byte(offset);
            if updated.grapheme_boundary(byte, true, true) != byte {
                return false;
            }
        }
        let block = &mut self.blocks[at];
        block.range.end = new_end;
        let slice = updated.slice(block.range.clone());
        block.content_hash = fnv1a64(slice.as_bytes());
        if self.source_mode {
            block.physical_lines = slice.split_inclusive('\n').count() as u32;
        }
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
        self.buffer.remove(chars.clone());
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
    let line = buffer.char_to_line(target);
    let boundary = buffer.line_to_char(line).unwrap_or(start);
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
            containers: Vec::new(),
            convergeable: region.start == 0,
            resume: None,
        });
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
        while start < current.end {
            let end = page_end(self.buffer, start, current.end);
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
                    containers: Vec::new(),
                    convergeable: first && current.convergeable && current.containers.is_empty(),
                    resume: current.resume.take(),
                },
                Some(Page {
                    first,
                    last: end == current.end,
                    top_level_fence: current.leaf == BlockKind::FencedCode
                        && current.containers.is_empty(),
                }),
            );
            start = end;
            first = false;
        }
    }
}
