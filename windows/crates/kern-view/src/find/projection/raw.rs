//! Source and rendered text with an identity map both use the rope. Keep
//! just the offsets and the last query for each run of complete lines.
//! No document bytes are copied or retained outside the normal snapshot.
use super::{edits::Bounds, matches::LastQuery, parallel::SECTION, TextBuffer};
use std::{ops::Range, sync::Arc};

#[derive(Debug, Default)]
pub(super) struct Pages(pub Vec<Page>);

#[derive(Debug, Clone)]
pub(super) struct Page {
    pub range: Range<usize>,
    pub last_query: Arc<LastQuery>,
}

impl Pages {
    pub fn build(
        buffer: &TextBuffer,
        reuse: Option<(&Self, Bounds)>,
        cancelled: &impl Fn() -> bool,
    ) -> Option<Self> {
        let size = buffer.len_bytes();
        if size < SECTION * 2 {
            return Some(Self::default());
        }
        let mut pages = Vec::with_capacity(size / SECTION + 2);
        let mut end = size;
        let mut suffix = &[][..];
        if let Some((old, bounds)) = reuse {
            if let Some(last) = old.0.last() {
                // Only the last page can end without LF. Rebuild it if
                // the edit appends bytes to a previously unterminated line.
                let prior = last.range.end;
                let prefix = old
                    .0
                    .partition_point(|p| p.range.end <= bounds.head_bytes && p.range.end < prior);
                pages.extend_from_slice(&old.0[..prefix]);
                let rest = &old.0[prefix..];
                // Include the preceding LF in the proof. Removing just
                // that byte can create a match across the old boundary.
                let split = rest.partition_point(|p| prior - p.range.start >= bounds.tail_bytes);
                suffix = &rest[split..];
                if let Some(first) = suffix.first() {
                    end = size - (prior - first.range.start);
                }
            }
        }
        let mut start = pages.last().map_or(0, |p| p.range.end);
        while start < end {
            if cancelled() {
                return None;
            }
            let next = if end - start <= SECTION + SECTION / 2 {
                end
            } else {
                buffer
                    .next_line_byte(start + SECTION)
                    .unwrap_or(end)
                    .min(end)
            };
            pages.push(Page {
                range: start..next,
                last_query: Arc::default(),
            });
            start = next;
        }
        for page in suffix {
            let next = start + page.range.len();
            pages.push(Page {
                range: start..next,
                last_query: page.last_query.clone(),
            });
            start = next;
        }
        debug_assert_eq!(start, size);
        Some(Self(pages))
    }

    pub fn bytes(&self) -> usize {
        self.0.capacity() * std::mem::size_of::<Page>()
            + self
                .0
                .iter()
                .map(|p| std::mem::size_of::<LastQuery>() + p.last_query.bytes())
                .sum::<usize>()
    }
}
