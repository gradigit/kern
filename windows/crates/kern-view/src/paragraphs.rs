//! Extra empty paragraphs are presentation rows. The Markdown scanner
//! intentionally skips blank lines, and a normal paragraph separator must
//! not take up another row. Keep one record per *run* of extra paragraphs.
//! It names the next block, so changing a font or rewrapping needs no rescan.

use kern_core::BlockIndex;
use kern_layout::{LayoutView, TextMetrics};

#[derive(Debug, Default)]
pub(super) struct EmptyRows {
    runs: Vec<Run>,
    revision: Option<u64>,
    blocks: usize,
}

#[derive(Debug, Clone, Copy)]
struct Run {
    block: usize,
    before: usize,
    count: usize,
}

impl Run {
    fn new(index: &BlockIndex, block: usize) -> Option<Self> {
        let blocks = index.blocks();
        let buffer = index.text_buffer();
        let start = if block == 0 {
            0
        } else {
            blocks[block - 1].range.end
        };
        let end = blocks
            .get(block)
            .map_or(buffer.len_chars(), |b| b.range.start);
        let last = block == blocks.len();
        // Almost all gaps are a single LF or empty. The preceding block
        // owns the LF at the end of its last non-blank line.
        if !last && block > 0 && end <= start + 1 {
            return None;
        }
        if last && start > 0 && !matches!(buffer.char_at(start - 1), Some('\r' | '\n')) {
            return None;
        }
        let breaks = buffer
            .char_to_line(end)
            .saturating_sub(buffer.char_to_line(start));
        let count = (breaks + usize::from(block == 0)) / 2 + usize::from(last);
        (count > 0).then_some(Self {
            block,
            before: 0,
            count,
        })
    }

    fn first_line(self, index: &BlockIndex) -> usize {
        if self.block == 0 {
            0
        } else {
            index
                .text_buffer()
                .char_to_line(index.blocks()[self.block - 1].range.end)
        }
    }

    fn offset(self, index: &BlockIndex, row: usize) -> usize {
        let buffer = index.text_buffer();
        let line = self.first_line(index) + 2 * row + usize::from(self.block != 0);
        buffer
            .line_to_char(line)
            .map_or(buffer.len_bytes(), |pos| buffer.char_to_byte(pos))
    }
}

impl EmptyRows {
    pub fn sync(&mut self, index: &BlockIndex, enabled: bool) {
        if !enabled {
            self.runs.clear();
            self.revision = None;
            return;
        }
        let rev = index.revision();
        if self.revision == Some(rev) {
            return;
        }
        let blocks = index.blocks().len();
        // A reparse can affect the gaps on both sides of its half-open
        // block range. After a batch edit only the last range is available.
        let changed = index
            .last_reparse_range()
            .filter(|_| self.revision == rev.checked_sub(1))
            .unwrap_or(0..blocks);
        let start = self.runs.partition_point(|g| g.block < changed.start);
        let old_end = self.blocks - (blocks - changed.end);
        let end = self.runs.partition_point(|g| g.block <= old_end);
        let mut before = start
            .checked_sub(1)
            .map_or(0, |i| self.runs[i].before + self.runs[i].count);
        let old_before = self.runs.get(end).map_or(self.count(), |g| g.before);
        let mut after = start;
        self.runs.splice(
            start..end,
            (changed.start..=changed.end).filter_map(|block| {
                let mut gap = Run::new(index, block)?;
                gap.before = before;
                before += gap.count;
                after += 1;
                Some(gap)
            }),
        );
        if before != old_before || blocks != self.blocks {
            for gap in &mut self.runs[after..] {
                gap.block = gap.block - old_end + changed.end;
                gap.before = gap.before - old_before + before;
            }
        }
        self.revision = Some(rev);
        self.blocks = blocks;
    }

    pub fn count(&self) -> usize {
        self.runs.last().map_or(0, |g| g.before + g.count)
    }

    /// Entry point when stepping horizontally into the gap before a block.
    pub fn boundary(&self, index: &BlockIndex, block: usize, forward: bool) -> Option<usize> {
        let run = self.runs[self.runs.binary_search_by_key(&block, |g| g.block).ok()?];
        Some(run.offset(index, if forward { 0 } else { run.count - 1 }))
    }

    /// Find the blank row containing a source position. Return its global
    /// row number and the next real block.
    pub fn at_source(&self, index: &BlockIndex, at: usize) -> Option<(usize, usize)> {
        if self.runs.is_empty() {
            return None;
        }
        let buffer = index.text_buffer();
        let pos = buffer.byte_to_char(at);
        let blocks = index.blocks();
        let block = blocks.partition_point(|b| b.range.start <= pos);
        if block > 0 && pos < blocks[block - 1].range.end {
            return None;
        }
        let run = self.runs[self.runs.binary_search_by_key(&block, |g| g.block).ok()?];
        let line = buffer
            .char_to_line(pos)
            .saturating_sub(run.first_line(index));
        let row = (line + usize::from(block == 0)) / 2;
        Some((run.before + row.min(run.count - 1), block))
    }

    pub fn before_y<M: TextMetrics>(&self, layout: &LayoutView<'_, M>, y: f32) -> usize {
        let next = self
            .runs
            .partition_point(|g| layout.block_origin(g.block).0 <= y);
        self.runs.get(next).map_or(self.count(), |g| g.before)
    }

    /// Document y to layout y and the source position in an empty row,
    /// if any. A run collapses to the top of the next real block.
    pub fn at_y<M: TextMetrics>(
        &self,
        index: &BlockIndex,
        layout: &LayoutView<'_, M>,
        step: f32,
        y: f32,
    ) -> (f32, Option<usize>) {
        let top = |g: &Run| layout.block_origin(g.block).0 + step * g.before as f32;
        let next = self.runs.partition_point(|g| top(g) <= y);
        if next == 0 {
            return (y, None);
        }
        let run = self.runs[next - 1];
        let origin = layout.block_origin(run.block).0;
        let projected = y - step * (run.before + run.count) as f32;
        if projected >= origin {
            (projected, None)
        } else {
            let row = (((y - top(&run)) / step) as usize).min(run.count - 1);
            (origin, Some(run.offset(index, row)))
        }
    }
}
