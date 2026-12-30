//! Build independent ranges of complete Markdown blocks off the window thread.
//! A short edit needs just the affected sections. Each owns the gap before
//! its first block and the last section also owns any trailing whitespace.
use super::{
    edits::Bounds, sections::Section, BlockIndex, History, Projection, SearchDocument, Sections,
};
use kern_core::{block_index::DocumentSection, DefinitionMap};
use std::{
    ops::{Deref, Range},
    sync::{Arc, Weak},
};

pub(super) const SECTION: usize = 64 * 1024;
const PER_THREAD: usize = 2 * SECTION;

/// Run the first batch on the caller, release other batches in source
/// order, and fall back to local execution if a thread cannot start.
pub(super) fn ordered<T: Sync, R: Send>(
    items: &[T],
    max: usize,
    cancelled: &impl Fn() -> bool,
    project: impl Fn(&[T]) -> Option<Vec<R>> + Sync,
    mut emit: impl FnMut(R),
) -> Option<()> {
    let max = max.min(items.len());
    let lanes = if max < 2 {
        1
    } else {
        std::thread::available_parallelism().map_or(1, |n| n.get().saturating_sub(1).clamp(1, max))
    };
    if lanes == 1 {
        for result in project(items)? {
            emit(result);
        }
        return Some(());
    }
    let project = &project;
    std::thread::scope(|scope| {
        let mut batches = items.chunks((items.len() + lanes - 1) / lanes);
        let here = batches.next()?;
        let mut tasks = Vec::with_capacity(lanes - 1);
        for batch in batches {
            if cancelled() {
                return None;
            }
            let task = std::thread::Builder::new()
                .name("Kern Find".into())
                .spawn_scoped(scope, move || project(batch))
                .ok();
            tasks.push((task, batch));
        }
        for result in project(here)? {
            emit(result);
        }
        for (task, batch) in tasks {
            let group = match task {
                Some(worker) => worker.join().expect("find worker panicked")?,
                None => project(batch)?,
            };
            for result in group {
                emit(result);
            }
        }
        Some(())
    })
}

struct Job {
    blocks: Range<usize>,
    source: Range<usize>,
}

impl SearchDocument {
    /// Prepare a large rendered snapshot away from the message thread.
    pub fn build_background(
        index: &BlockIndex,
        cancelled: impl Fn() -> bool + Sync,
    ) -> Option<Self> {
        Self::with_reader(
            || Some(index),
            &cancelled,
            None,
            &History::default(),
            &Weak::new(),
        )
    }

    pub(crate) fn with_reader<R: Deref<Target = BlockIndex>>(
        read: impl Fn() -> Option<R> + Sync,
        cancelled: &(impl Fn() -> bool + Sync),
        previous: Option<&Self>,
        history: &History,
        definitions: &Weak<DefinitionMap>,
    ) -> Option<Self> {
        let index = read()?;
        if cancelled() {
            return None;
        }
        let revision = index.revision();
        let reuse = previous.and_then(|old| {
            let bounds = history.unchanged(old.stamp.as_ref()?, revision)?;
            Some((old, bounds))
        });
        let mut doc = if index.is_source() {
            let source = index.text_buffer().clone();
            drop(index);
            Self::plain(source)
        } else if let Some((section, span)) = reuse
            .filter(|(old, _)| old.visible.is_none())
            .and_then(|(_, bounds)| identity_check(&index, bounds))
        {
            // A previous identity map covers both untouched ends. Check
            // the intervening complete blocks before reusing the raw text.
            let source = index.text_buffer().clone();
            let current = definitions.upgrade();
            let needs_map = index.has_definition_candidates() && current.is_none();
            drop(index);
            let plain = !needs_map
                && Projection::read(
                    section,
                    current.as_deref().unwrap_or(&DefinitionMap::new()),
                    &source,
                    span.len(),
                    cancelled,
                )?
                .identity(&span);
            drop(current);
            if plain {
                Self::plain(source)
            } else {
                Self::sections(read()?, &read, None, SECTION, 8, definitions, cancelled)?
            }
        } else {
            let reuse = reuse.and_then(|(old, b)| Some((old.visible.as_ref()?, b)));
            Self::sections(index, &read, reuse, SECTION, 8, definitions, cancelled)?
        };
        if doc.visible.is_none() {
            doc.raw = super::raw::Pages::build(
                &doc.source,
                reuse.map(|(old, b)| (&old.raw, b)),
                cancelled,
            )?;
        }
        doc.stamp = Some(history.stamp(revision));
        Some(doc)
    }

    #[cfg(test)]
    pub(super) fn split_build(
        index: &BlockIndex,
        lanes: usize,
        cancelled: &(impl Fn() -> bool + Sync),
    ) -> Option<Self> {
        let step = (index.text_buffer().len_bytes() / lanes).max(1);
        Self::sections(
            index,
            &|| Some(index),
            None,
            step,
            lanes,
            &Weak::new(),
            cancelled,
        )
    }

    fn sections<R: Deref<Target = BlockIndex>>(
        index: R,
        read: &(impl Fn() -> Option<R> + Sync),
        reuse: Option<(&Sections, Bounds)>,
        step: usize,
        max_lanes: usize,
        definitions: &Weak<DefinitionMap>,
        cancelled: &(impl Fn() -> bool + Sync),
    ) -> Option<Self> {
        if cancelled() {
            return None;
        }
        let blocks = index.blocks();
        if index.is_source() || blocks.len() < 2 {
            return Self::build(&index, definitions.upgrade().as_deref(), cancelled);
        }
        let source = index.text_buffer().clone();
        let size = source.len_bytes();
        let mut view = Sections::default();
        let mut tail = Vec::new();
        if let Some((old, bounds)) = reuse {
            old.keep_ends(&index, bounds, &mut view, &mut tail);
        }

        let (mut first, mut start) = view
            .pages
            .last()
            .map_or((0, 0), |s| (s.blocks.end, s.source.end));
        let (limit, end) = tail
            .first()
            .map_or((blocks.len(), size), |s| (s.blocks.start, s.source.start));
        let mut jobs = Vec::new();
        let dirty_bytes = end - start;
        while first < limit {
            // Planning can itself involve hundreds of rope seeks. An edit
            // must be able to retire this reader during planning too.
            if cancelled() {
                return None;
            }
            let mut next = limit;
            let mut at = end;
            if end - start > step {
                let target = source.byte_to_char(start + step);
                let cut = blocks[first..limit].partition_point(|b| b.range.start < target);
                next = index.logical_blocks(first + cut.saturating_sub(1)).end;
                if next < limit {
                    at = source.char_to_byte(blocks[next - 1].range.end);
                }
            }
            jobs.push(Job {
                blocks: first..next,
                source: start..at,
            });
            first = next;
            start = at;
        }

        // The editor supplies its current map. Standalone callers may
        // instead need to resolve it once from the complete document.
        let empty = DefinitionMap::new();
        let resolved = if index.has_definition_candidates() && definitions.strong_count() == 0 {
            Some(Arc::new(index.definitions().clone()))
        } else {
            None
        };
        // Only pin the live index while copying a section's block headers.
        // Parsing, projection, allocation and joins can all outlive an edit.
        drop(index);
        let max = max_lanes.min(dirty_bytes / PER_THREAD);
        let project = |batch: &[Job]| -> Option<Vec<Section>> {
            let mut result = Vec::with_capacity(batch.len());
            for job in batch {
                if cancelled() {
                    return None;
                }
                let index = read()?;
                let section = DocumentSection::detached(&index, job.blocks.clone())?;
                let current = definitions.upgrade();
                drop(index);
                let data = Projection::read(
                    section,
                    current.as_deref().or(resolved.as_deref()).unwrap_or(&empty),
                    &source,
                    job.source.len(),
                    cancelled,
                )?;
                drop(current);
                result.push(Section::new(job.blocks.clone(), job.source.clone(), data));
            }
            Some(result)
        };
        ordered(&jobs, max, cancelled, project, |s| view.push(s))?;
        if cancelled() {
            return None;
        }
        for section in tail {
            view.push(section);
        }
        Some(Self {
            source,
            visible: (!view.identity()).then_some(view),
            raw: super::raw::Pages::default(),
            stamp: None,
        })
    }
}

/// Check an edit to an otherwise unformatted document. Include the gap
/// preceding the changed block, and extend through any shared syntax.
/// The proof must cover the byte interval as well as the block interval.
/// Large replacements can use the usual parallel projection instead.
fn identity_check(
    index: &BlockIndex,
    bounds: Bounds,
) -> Option<(DocumentSection<'static>, Range<usize>)> {
    let blocks = index.blocks();
    let source = index.text_buffer();
    let size = source.len_bytes();
    if size < 2 * SECTION || blocks.is_empty() {
        return None;
    }
    let begin = index
        .logical_blocks(bounds.prefix.min(blocks.len() - 1))
        .start;
    let last = (blocks.len().saturating_sub(bounds.suffix + 1)).max(begin);
    let end = index.logical_blocks(last).end;
    let start = if begin == 0 {
        0
    } else {
        source.char_to_byte(blocks[begin - 1].range.end)
    };
    let stop = if end == blocks.len() {
        size
    } else {
        source.char_to_byte(blocks[end - 1].range.end)
    };
    if start > bounds.head_bytes || size - stop > bounds.tail_bytes || stop - start > 2 * SECTION {
        return None;
    }
    Some((DocumentSection::detached(index, begin..end)?, start..stop))
}

impl Sections {
    fn keep_ends(
        &self,
        index: &BlockIndex,
        bounds: Bounds,
        head: &mut Sections,
        tail: &mut Vec<Section>,
    ) {
        let Some(last) = self.pages.last() else {
            return;
        };
        let blocks = index.blocks();
        let size = index.text_buffer().len_bytes();
        let total = last.blocks.end;
        // A flat projection (including a single Markdown block) carries
        // no partition information. It cannot contribute a complete end.
        if total == 0 {
            return;
        }
        let prior = last.source.end;
        // Rebuild through the final block when its trailing gap can change.
        for old in &self.pages {
            if old.blocks.end > bounds.prefix
                || old.source.end > bounds.head_bytes
                || old.blocks.end >= total
                || old.blocks.end >= blocks.len()
                || !blocks[old.blocks.end - 1].ends_block()
            {
                break;
            }
            head.push(old.clone());
        }
        let min = head.pages.last().map_or(0, |s| s.blocks.end);
        for old in self.pages[head.pages.len()..].iter().rev() {
            let n = total - old.blocks.start;
            let bytes = prior - old.source.start;
            if n > bounds.suffix
                || bytes > bounds.tail_bytes
                || n >= blocks.len() - min
                || !blocks[blocks.len() - n].starts_block()
            {
                break;
            }
            let mut s = old.clone();
            let pos = blocks.len() - n;
            s.blocks = pos..pos + old.blocks.len();
            s.source = size - bytes..size - bytes + old.source.len();
            tail.push(s);
        }
        tail.reverse();
    }
}
