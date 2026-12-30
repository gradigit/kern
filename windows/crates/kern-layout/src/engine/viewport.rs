//! Layout policy used by the interactive editor. Geometry consumers such
//! as export and conformance tests can still request a full LayoutEngine.
//! Large documents have compact height, line and display prefix summaries.
//! Only blocks near an interaction own display maps, shaped runs and stops.

use super::*;

const WINDOW_THRESHOLD: usize = 1024;
const CACHE_BLOCKS: usize = 384;

fn use_window(index: &BlockIndex) -> bool {
    index.blocks().len() >= WINDOW_THRESHOLD || index.text_buffer().len_chars() >= 32 * 1024
}

/// Layout for a single editor, borrowing the current index when queried.
/// Call `prepare_viewport` and `prepare_position` before using pixel geometry.
/// Block source ranges are exact everywhere. On a large document other
/// offscreen geometry is estimated until visited. Measuring an evicted
/// block again preserves the prefix sums learned on its last visit.
pub struct EditorLayout<M: TextMetrics> {
    pub(super) engine: LayoutEngine<M>,
    window: Option<Box<Window>>,
}

#[derive(Default)]
struct Window {
    slots: HashMap<usize, BlockSlot>,
    scratch: WrapScratch,
}

impl<M: TextMetrics> std::fmt::Debug for EditorLayout<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EditorLayout")
            .field("blocks", &self.block_count())
            .field("resident", &self.resident_blocks())
            .finish()
    }
}

impl<M: TextMetrics> EditorLayout<M> {
    pub fn new_with_inset(index: &BlockIndex, width: f32, metrics: M, inset: f32) -> Self {
        Self::new_with_definitions(index, width, metrics, inset, None)
    }

    /// Start from the navigation index when leaving Source mode. Like
    /// [Self::sync_with_definitions], a supplied map must refer to this
    /// exact revision, including span positions.
    pub fn new_with_definitions(
        index: &BlockIndex,
        width: f32,
        metrics: M,
        inset: f32,
        known: Option<&DefinitionMap>,
    ) -> Self {
        let windowed = metrics.document_layout() && use_window(index);
        let mut engine = LayoutEngine::empty(index, metrics, inset, known);
        if !windowed {
            engine.sync(index, width, Reveal::NONE);
            return Self {
                engine,
                window: None,
            };
        }
        engine.inline_cache = InlineCache::with_capacity(CACHE_BLOCKS);
        engine.width = width;
        engine.text_bytes = index.text_buffer().len_bytes();
        engine.text_chars = index.text_buffer().len_chars();
        reset_summaries(&mut engine, index);
        Self {
            engine,
            window: Some(Box::default()),
        }
    }

    pub fn layout<'a>(&'a self, index: &'a BlockIndex) -> LayoutView<'a, M> {
        LayoutView {
            engine: &self.engine,
            resident: self.window.as_ref().map(|window| (index, &window.slots)),
        }
    }

    pub fn is_windowed(&self) -> bool {
        self.window.is_some()
    }

    pub fn resident_blocks(&self) -> usize {
        self.window
            .as_ref()
            .map_or_else(|| self.engine.block_count(), |window| window.slots.len())
    }

    pub fn block_count(&self) -> usize {
        self.engine.heights.len()
    }

    pub fn line_count(&self) -> usize {
        self.engine.line_count()
    }

    pub fn total_height(&self) -> f32 {
        self.engine.total_height()
    }

    pub fn metrics(&self) -> &M {
        self.engine.metrics()
    }

    pub fn set_metrics(&mut self, metrics: M) {
        self.engine.set_metrics(metrics);
    }

    pub fn set_inset(&mut self, inset: f32) {
        self.engine.set_inset(inset);
    }

    /// Synchronize the sparse maps without walking or constructing maps for
    /// the rest of the file. The owning view supplies its rebased definitions.
    pub fn sync_with_definitions(
        &mut self,
        index: &BlockIndex,
        width: f32,
        reveal: Reveal,
        definitions: &DefinitionMap,
    ) -> SyncStats
    where
        M: Clone,
    {
        // Promote an empty editor before a large paste can build dense slots.
        if self.window.is_none() && self.engine.metrics.document_layout() && use_window(index) {
            let mut stats = SyncStats {
                lines_before: self.engine.line_count(),
                blocks_total: index.blocks().len(),
                summary_rebuilt: true,
                width_changed: self.engine.width != width,
                metrics_changed: self.engine.metrics_dirty,
                inset_changed: self.engine.inset_dirty,
                ..SyncStats::default()
            };
            let old_stamp = self.engine.definitions_stamp;
            *self = Self::new_with_inset(
                index,
                width,
                self.engine.metrics.clone(),
                self.engine.requested_inset,
            );
            self.engine.last_reveal = reveal;
            stats.definitions_changed = old_stamp != self.engine.definitions_stamp;
            stats.lines_after = self.engine.line_count();
            return stats;
        }
        let engine = &mut self.engine;
        let Some(window) = &mut self.window else {
            return engine.sync_with_definitions(index, width, reveal, definitions);
        };
        let width = if width.is_nan() { 0.0 } else { width };
        engine.sync_options(index);
        let n = index.blocks().len();
        let mut stats = SyncStats {
            lines_before: engine.line_count(),
            blocks_total: n,
            width_changed: engine.width != width,
            metrics_changed: engine.metrics_dirty,
            inset_changed: engine.inset_dirty,
            ..SyncStats::default()
        };
        let edited = engine.last_revision != index.revision();
        if !edited && engine.last_reveal == reveal && stats.is_empty() {
            stats.lines_after = stats.lines_before;
            return stats;
        }
        let single = engine.last_revision.wrapping_add(1) == index.revision();
        let changed = index
            .last_reparse_range()
            .filter(|_| single)
            .unwrap_or(0..0);
        if edited {
            stats.definitions_changed = engine.reconcile_definitions(index, Some(definitions)).1;
        }
        engine.width = width;
        engine.inset = engine.requested_inset;
        engine.inset_dirty = false;
        engine.metrics_dirty = false;
        engine.presentation_dirty = false;
        let bytes = index.text_buffer().len_bytes();
        let delta = bytes as isize - engine.text_bytes as isize;
        engine.text_bytes = bytes;
        engine.text_chars = index.text_buffer().len_chars();
        engine.last_revision = index.revision();
        engine.last_reveal = reveal;

        if stats.width_changed
            || stats.metrics_changed
            || stats.inset_changed
            || stats.definitions_changed
            || (edited && !single)
        {
            window.slots.clear();
            reset_summaries(engine, index);
            stats.summary_rebuilt = true;
        } else {
            let old_n = engine.heights.len();
            if old_n != n {
                // Keep the exact measured suffix across Enter, paste, undo
                // and deletion. Only the parser's replacement range is new.
                let old_end = old_n - (n - changed.end);
                let old = changed.start..old_end;
                let blocks = &index.blocks()[changed.clone()];
                let estimate = Estimate::new(engine);
                let mut heights = std::mem::take(&mut engine.heights.values);
                heights.splice(
                    old.clone(),
                    blocks.iter().map(|block| estimate.height(block)),
                );
                engine.heights.rebuild_owned(heights);
                engine
                    .line_counts
                    .splice(old.clone(), blocks.iter().map(|b| b.physical_lines()));
                engine
                    .display_counts
                    .splice(old, blocks.iter().map(|b| b.range.len()));
                let shifted = window
                    .slots
                    .drain()
                    .filter_map(|(at, mut slot)| {
                        if at < changed.start {
                            Some((at, slot))
                        } else if at >= old_end {
                            slot.source = shifted_range(&slot.source, delta);
                            Some((at - old_end + changed.end, slot))
                        } else {
                            None
                        }
                    })
                    .collect();
                window.slots = shifted;
                stats.summary_rebuilt = true;
            }
            // Only the resident set is touched. A reparse often covers
            // unchanged blocks before the keystroke. Keep their shaped maps.
            let mut replace = Vec::new();
            for (&at, slot) in &mut window.slots {
                let block = &index.blocks()[at];
                if edited && old_n == n {
                    if changed.contains(&at) {
                        slot.source = index.block_byte_range(at).expect("resident block");
                    } else if at >= changed.end {
                        slot.source = shifted_range(&slot.source, delta);
                    }
                }
                let stale = slot.reveal_key != reveal_key(index, at, &slot.source, bytes, reveal)
                    || (edited
                        && (slot.id != block.id
                            || slot.content_hash != block.content_hash
                            || slot.leaf != block.layout_leaf()
                            || slot.containers != block.container_path()
                            || slot.definition_overlap
                                != definition_overlap(engine.definitions.spans(), &slot.source)));
                if stale {
                    replace.push(at);
                }
            }
            for at in replace {
                window.slots.remove(&at);
                window.load(engine, index, at);
                stats.blocks_rebuilt += 1;
            }
            // A same-count reparse can change a block outside the cache
            // (for instance when closing a fence). Forget its old height.
            if edited && old_n == n {
                let estimate = Estimate::new(engine);
                for at in changed {
                    if !window.slots.contains_key(&at) {
                        let block = &index.blocks()[at];
                        engine.heights.update(at, estimate.height(block));
                        engine.line_counts.set(at, block.physical_lines());
                        engine.display_counts.set(at, block.range.len());
                    }
                }
            }
        }
        stats.lines_after = engine.line_count();
        stats
    }

    /// Re-measure resident blocks containing a changed attachment. Retain
    /// source mappings, parse caches and the heights of every other block.
    /// Return the change in height before the block at the top of the view.
    pub fn refresh_widgets(
        &mut self,
        index: &BlockIndex,
        top: f32,
        changed: &impl Fn(&kern_core::WidgetKind) -> bool,
    ) -> f32 {
        let engine = &mut self.engine;
        let pivot = engine.heights.prefix_le(top);
        let origin = engine.heights.prefix(pivot);
        let width = content_width(engine.width, engine.inset);
        let mut scratch = WrapScratch::default();
        let mut measure = |at: usize, slot: &mut BlockSlot| {
            if !slot.map.entries().iter().any(|entry| {
                matches!(&entry.kind, kern_core::DisplayKind::Widget { widget, .. } if changed(widget))
            }) {
                return;
            }
            slot.atoms.clear();
            slot.lines = slot_lines(
                &slot.map,
                slot.map.source(),
                &engine.metrics,
                width,
                index,
                at,
                &slot.atoms,
                &mut scratch,
            );
            slot.height = slot_height(&slot.lines);
            slot.generation = engine.next_generation;
            engine.next_generation += 1;
            engine.heights.update(at, slot.height);
            engine.line_counts.set(at, slot.lines.len());
        };
        if let Some(window) = &mut self.window {
            let mut grids = HashMap::new();
            for (&at, slot) in &mut window.slots {
                let generation = slot.generation;
                measure(at, slot);
                if generation != slot.generation {
                    if let Some(key) = slot.atoms.grid().and_then(|g| g.paged_key()) {
                        grids.insert(key, at);
                    }
                }
            }
            for &at in grids.values() {
                if let Some(mut slot) = window.slots.remove(&at) {
                    window.align_paged_table(&mut slot, true);
                    window.slots.insert(at, slot);
                }
            }
        } else {
            for (at, slot) in engine.slots.iter_mut().enumerate() {
                measure(at, slot);
            }
        }
        (engine.heights.prefix(pivot) - origin) as f32
    }

    /// Pin both sides of an insertion position. A shared boundary can
    /// belong to either block, depending on the caret's affinity.
    pub fn prepare_position(&mut self, index: &BlockIndex, source: usize) {
        let Some(window) = &mut self.window else {
            return;
        };
        let at = block_at(index, source);
        let n = index.blocks().len();
        for pos in at.saturating_sub(1)..(at + 2).min(n) {
            window.load(&mut self.engine, index, pos);
        }
    }

    /// Materialize the screen, an additional page on each side for keyboard
    /// motion, and the selection endpoints. Return the scroll adjustment
    /// that keeps the same block under the top edge as estimates are refined.
    pub fn prepare_viewport(
        &mut self,
        index: &BlockIndex,
        top: f32,
        height: f32,
        head: usize,
        anchor: usize,
    ) -> f32 {
        let Some(window) = &mut self.window else {
            return 0.0;
        };
        let n = index.blocks().len();
        if n == 0 {
            return 0.0;
        }
        let engine = &mut self.engine;
        let pivot = engine.heights.prefix_le(top).min(n - 1);
        let origin = engine.heights.prefix(pivot);
        let old = engine.heights.value(pivot);
        let height = f64::from(height.max(engine.metrics.line_height()));
        let mut first = pivot;
        let mut last = pivot + 1;
        window.load(engine, index, pivot);
        let measured = engine.heights.value(pivot);
        let offset = (f64::from(top) - origin).clamp(0., old);
        let inside = if old > 0. && old != measured {
            offset / old * measured
        } else {
            offset
        };
        let mut above = inside;
        let mut below = measured - inside;
        while first > 0 && above < height {
            first -= 1;
            window.load(engine, index, first);
            above += engine.heights.value(first);
        }
        while last < n && below < 2.0 * height {
            window.load(engine, index, last);
            below += engine.heights.value(last);
            last += 1;
        }
        if window.slots.len() > CACHE_BLOCKS {
            let head = block_at(index, head);
            let anchor = block_at(index, anchor);
            window.slots.retain(|&at, _| {
                (first..last).contains(&at) || at.abs_diff(head) <= 1 || at.abs_diff(anchor) <= 1
            });
        }
        (engine.heights.prefix(pivot) - origin + inside - offset) as f32
    }
}

fn block_at(index: &BlockIndex, source: usize) -> usize {
    let at = index.text_buffer().byte_to_char(source);
    index
        .blocks()
        .partition_point(|b| b.range.start <= at)
        .saturating_sub(1)
}

impl Window {
    /// Preserve a common column layout even when an attachment finishes
    /// loading after one or more pages were measured.
    fn align_paged_table(&mut self, slot: &mut BlockSlot, refresh: bool) {
        let Some(grid) = slot.atoms.grid_mut() else {
            return;
        };
        let Some(key) = grid.paged_key() else {
            return;
        };
        let mut publish = refresh;
        for other in self
            .slots
            .values()
            .filter_map(|s| s.atoms.grid())
            .filter(|g| g.paged_key() == Some(key))
        {
            grid.widen_to(other);
            if !refresh {
                // Existing peers already share the same column widths.
                publish = grid.width > other.width + 0.001;
                break;
            }
        }
        if publish {
            for other in self
                .slots
                .values_mut()
                .filter_map(|s| s.atoms.grid_mut())
                .filter(|g| g.paged_key() == Some(key))
            {
                other.widen_to(grid);
            }
        }
    }
    fn load<M: TextMetrics>(
        &mut self,
        engine: &mut LayoutEngine<M>,
        index: &BlockIndex,
        at: usize,
    ) {
        if self.slots.contains_key(&at) {
            return;
        }
        let source = index
            .block_byte_range(at)
            .expect("index and layout in sync");
        let mut slot = build_slot(
            &mut engine.inline_cache,
            index,
            at,
            &source,
            engine.last_reveal,
            reveal_key(index, at, &source, engine.text_bytes, engine.last_reveal),
            engine.definitions_stamp,
            definition_overlap(engine.definitions.spans(), &source),
            &engine.definitions,
            &engine.metrics,
            content_width(engine.width, engine.inset),
            &mut engine.next_generation,
            &mut SyncStats::default(),
            &mut self.scratch,
        );
        self.align_paged_table(&mut slot, false);
        engine.heights.update(at, slot.height);
        engine.line_counts.set(at, slot.lines.len());
        engine.display_counts.set(at, slot.map.display_len());
        self.slots.insert(at, slot);
    }
}

struct Estimate {
    line: f64,
    paragraph: f64,
    columns: usize,
}

impl Estimate {
    fn new<M: TextMetrics>(engine: &LayoutEngine<M>) -> Self {
        let metrics = &engine.metrics;
        let width = content_width(engine.width, engine.inset);
        let columns = (width / (metrics.line_height() * 0.44).max(1.)).max(1.) as usize;
        let step = |first| {
            f64::from(
                metrics
                    .line_geometry(metrics.line_height(), ShapeStyle::REGULAR, first, 0)
                    .0
                    .max(1.),
            )
        };
        Self {
            line: step(false),
            paragraph: step(true),
            columns,
        }
    }

    fn height(&self, block: &kern_core::Block) -> f64 {
        let first = if block.semantic_leaf() == BlockKind::SourceLine
            || !block.starts_block()
            || !block.container_path().is_empty()
        {
            self.line
        } else {
            self.paragraph
        };
        let wraps = block.range.len().saturating_sub(1) / self.columns;
        let extra = block.physical_lines().saturating_sub(1).max(wraps);
        first + self.line * extra as f64
    }
}

fn reset_summaries<M: TextMetrics>(engine: &mut LayoutEngine<M>, index: &BlockIndex) {
    let estimate = Estimate::new(engine);
    let blocks = index.blocks();
    let mut heights = std::mem::take(&mut engine.heights.values);
    heights.clear();
    heights.extend(blocks.iter().map(|block| estimate.height(block)));
    engine.heights.rebuild_owned(heights);
    engine
        .line_counts
        .rebuild(blocks.iter().map(|b| b.physical_lines()));
    engine
        .display_counts
        .rebuild(blocks.iter().map(|b| b.range.len()));
}

impl BlockCounts {
    fn set(&mut self, index: usize, value: usize) {
        let old = self.prefix(index + 1) - self.prefix(index);
        self.add(index, value as isize - old as isize);
    }

    fn splice(&mut self, range: Range<usize>, replacement: impl Iterator<Item = usize>) {
        // Invert the Fenwick construction in place before moving the suffix.
        let mut values = std::mem::take(&mut self.tree);
        for i in (1..=self.len).rev() {
            let parent = i + (i & i.wrapping_neg());
            if parent <= self.len {
                values[parent] -= values[i];
            }
        }
        values.splice(range.start + 1..range.end + 1, replacement);
        self.rebuild(values.into_iter().skip(1));
    }
}
