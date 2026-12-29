//! Independent Markdown blocks can be projected concurrently. All jobs
//! borrow the same immutable index, including the reference definitions
//! and cross-page trees. The owner joins them in document order.
use super::{BlockIndex, Projection, SearchDocument};

impl SearchDocument {
    /// Prepare a large rendered snapshot away from the message thread. Small
    /// snapshots avoid creating threads. Check cancellation between blocks.
    pub fn build_background(
        index: &BlockIndex,
        cancelled: impl Fn() -> bool + Sync,
    ) -> Option<Self> {
        const PER_THREAD: usize = 128 * 1024;
        let max = (index.text_buffer().len_bytes() / PER_THREAD).min(8);
        let lanes = if max < 2 || index.is_source() {
            1
        } else {
            std::thread::available_parallelism().map_or(1, |n| n.get().saturating_sub(1).min(max))
        };
        Self::split_build(index, lanes, &cancelled)
    }

    pub(super) fn split_build(
        index: &BlockIndex,
        lanes: usize,
        cancelled: &(impl Fn() -> bool + Sync),
    ) -> Option<Self> {
        let blocks = index.blocks();
        if cancelled() {
            return None;
        }
        if lanes < 2 || index.is_source() || blocks.len() < 2 {
            return Self::build(index, None, cancelled);
        }
        let defs = index.definitions();
        let source = index.text_buffer();
        let step = source.len_chars() / lanes;
        let mut cuts = Vec::with_capacity(lanes + 1);
        cuts.push(0);
        for n in 1..lanes {
            let end = blocks.partition_point(|b| b.range.start < n * step);
            if cuts.last() != Some(&end) && end < blocks.len() {
                cuts.push(end);
            }
        }
        cuts.push(blocks.len());
        let project = |a: usize, b: usize| {
            let offset = |i: usize| {
                if i == 0 {
                    0
                } else {
                    source.char_to_byte(blocks[i - 1].range.end)
                }
            };
            Projection::read(index, defs, a..b, offset(b) - offset(a), cancelled)
        };
        // Run one section here too. Thread creation failures just assign
        // that slice to this worker. No partial document can escape.
        let sections = std::thread::scope(|scope| {
            let mut tasks = Vec::with_capacity(cuts.len() - 2);
            for pair in cuts[1..].windows(2) {
                let (a, b) = (pair[0], pair[1]);
                let task = std::thread::Builder::new()
                    .name("Kern Find".into())
                    .spawn_scoped(scope, move || project(a, b))
                    .ok();
                tasks.push((task, a, b));
            }
            let mut values = Vec::with_capacity(cuts.len() - 1);
            values.push(project(0, cuts[1])?);
            for (task, a, b) in tasks {
                values.push(match task {
                    Some(worker) => worker.join().expect("find worker panicked")?,
                    None => project(a, b)?,
                });
            }
            Some(values)
        })?;
        if cancelled() {
            return None;
        }
        Some(Self::from_projection(
            source.clone(),
            Projection::join(sections),
        ))
    }
}

impl Projection {
    fn join(sections: Vec<Self>) -> Self {
        let mut sections = sections.into_iter();
        let mut out = sections.next().expect("at least one section");
        let rest = sections.as_slice();
        out.text
            .reserve_exact(rest.iter().map(|s| s.text.len()).sum());
        // Only the first record of each section may grow during rebasing.
        out.markup
            .bytes
            .reserve_exact(rest.iter().map(|s| s.markup.bytes.len() + 16).sum());
        out.parts
            .bytes
            .reserve_exact(rest.iter().map(|s| s.parts.bytes.len() + 16).sum());
        for section in sections {
            out.parts.append(&section.parts, out.text.len());
            out.markup.append(&section.markup);
            out.text.push_str(&section.text);
        }
        out
    }
}
