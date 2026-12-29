//! Incremental layout: block-slot reuse over a [`BlockIndex`].
//!
//! A [`LayoutEngine`] keeps the layout of a document in sync with an evolving
//! [`BlockIndex`]. Each block owns a [`BlockSlot`] that stores its display map
//! and its visual lines **block-relative** (source offsets from the block
//! start, display offsets from 0, `y` from the block top), so an edit above a
//! block never rewrites it. [`LayoutView`] materializes absolute geometry on
//! demand and [`BlockMap`] rebases a block's map to its current position. A sync reuses every slot whose reuse key
//! `(block id, content hash, reveal key, definitions stamp)` is unchanged and
//! re-lays out only the rest; a block-level prefix index ([`BlockHeights`])
//! is updated per changed block in O(log n) when the block count is stable.
//!
//! # Reuse contract
//!
//! A slot may be reused only when all four key components match:
//!
//! - **id**: stable across edits for surviving blocks, but content can change
//!   under a stable id, so it is necessary and not sufficient.
//! - **content hash**: covers the raw block slice, container markers included.
//! - **reveal key**: the caret offset when it lies in the block's closed byte
//!   range (`start <= caret <= end`), `None` otherwise. A block outside the
//!   caret's range decorates identically under any reveal, so only affected
//!   blocks are keyed by the caret. The closed interval is conservative: at a
//!   shared boundary both neighbours rebuild.
//! - **definitions stamp**: a conservative fingerprint of every reference
//!   definition block (see [`definitions_stamp`]). It changes whenever a
//!   definition is added, removed, moved or edited, and only then.
//!
//! The per-slot key is not the whole reuse condition: the engine-wide wrap
//! width, content inset and text metrics also invalidate every slot's wrapped
//! lines (never its display map). A width, inset or metrics change re-wraps
//! every block, as [`SyncStats::width_changed`], [`SyncStats::inset_changed`]
//! and [`SyncStats::metrics_changed`] record.
//!
//! # Reparse-bounded sync
//!
//! After one edit, [`BlockIndex::last_reparse_range`] says which blocks the
//! parser actually re-scanned: everything outside is provably unchanged
//! (content preserved, char ranges shifted by the edit delta). The engine's
//! fast path audits and rebuilds only that window - widened for the blocks a
//! definition span or a caret can touch - and shifts the untouched suffix by
//! the net block delta, source ranges by the byte delta. A slot is reused there
//! only when its full reuse key still matches its block, so a re-assigned id or
//! a restructured block is rebuilt, never mis-reused. Anything the range cannot
//! prove (a width or metrics change, several edits between syncs) takes the
//! general path, which re-derives every slot from the index.
//!
//! # Numeric model
//!
//! Slots store original line heights (the metrics' `line_height`, grown by a
//! tall widget) and exact
//! `f64` local prefix sums. Absolute tops are `f32(block_prefix + local_y)`
//! with the block prefix an exact `f64` sum of block heights, so they are the
//! same `f32` images [`Layout`](crate::Layout) computes from a document-wide
//! sequential `f64` prefix. A line's exposed height is the `f32` difference of
//! consecutive tops, exactly as in [`Layout`](crate::Layout).
//!
//! Non-finite line heights are out of contract: [`Layout`](crate::Layout)
//! differences tops (`inf - inf` becomes `NaN` after the first line) while the
//! engine sums exactly (`inf`). Finite metrics - including fractional and zero
//! heights - agree exactly.
//!
//! # Document lineage
//!
//! An engine belongs to one evolving document. [`LayoutEngine::sync`] must be
//! called with that document's index after edits, never with an unrelated one:
//! block ids restart per document and reuse is keyed by them.
//!
//! # Definitions
//!
//! Decoration needs the document's link reference definitions (to resolve
//! references) and their source spans (to hide them). The engine retains a
//! [`DefinitionMap`] across syncs and refreshes it only when its definitions
//! stamp changes - a definition was added, removed, moved or edited - so an
//! ordinary keystroke never pays the full-document definition parse. On other
//! edits the retained map is shifted by the edit envelope
//! ([`BlockIndex::last_edit`]) with [`DefinitionMap::rebase`]. A caller that
//! owns the map itself can hand it in with
//! [`LayoutEngine::sync_with_definitions`]; the stamp still decides whether it
//! is accepted or rebuilt.

use std::collections::HashMap;
use std::ops::Range;

use kern_core::{
    decorate_block_with_source_into, decorate_into, Affinity, BlockIndex, BlockKind, Container,
    DecorationPiece, DefinitionMap, DisplayEntry, DisplayLine, DisplayMap, InlineCache, Reveal,
};

use crate::geometry::{Point, Rect};
use crate::layout::{
    content_width, sanitized_inset, wrap_display_line_into, AtomCache, BlockLayout, LineBox,
    Viewport, WrapScratch,
};
use crate::metrics::{MockMetrics, ShapeStyle, TextMetrics};

mod viewport;
pub use viewport::EditorLayout;

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

fn fnv1a64(hash: u64, bytes: &[u8]) -> u64 {
    let mut hash = hash;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

fn fold_u64(hash: u64, value: u64) -> u64 {
    fnv1a64(hash, &value.to_le_bytes())
}

/// Fingerprint of a document's reference definitions.
///
/// Derived from the definition map itself - its attribution-aware
/// [`DefinitionMap::identity`] and its resolution
/// [`DefinitionMap::fingerprint`] - not from a per-block text heuristic. Two
/// states with equal stamps resolve every label the same way and hide the
/// same constructs (modulo a 64-bit collision). Span positions are not part
/// of it: a shift moves spans and blocks together and layout slots key on the
/// per-block relative span overlap instead.
///
/// This builds the index's definition map (cached per document revision), so
/// it is meant for tests, benchmarks and diagnostics; [`LayoutEngine`]
/// computes the same value from its retained map with
/// [`definitions_map_stamp`].
pub fn definitions_stamp(index: &BlockIndex) -> u64 {
    definitions_map_stamp(index.definitions())
}

/// [`definitions_stamp`] of an already-built definition map.
///
/// Covers the map's attribution-aware identity and its resolution
/// fingerprint - everything semantic. Span *positions* are deliberately not
/// hashed here: an edit shifts every later span and block together, so a
/// position-sensitive global stamp would invalidate every slot on every
/// keystroke. Positional staleness is handled per block by the engine's
/// relative span-overlap key instead.
pub fn definitions_map_stamp(definitions: &DefinitionMap) -> u64 {
    let mut hash = FNV_OFFSET;
    hash = fold_u64(hash, definitions.identity());
    hash = fold_u64(hash, definitions.fingerprint());
    hash
}

/// Conservative fold of the block context that can hold a definition.
///
/// Folds `(block id, content hash)` over every block whose source text
/// contains `]:` (a definition's closing marker) or `[` (a label opener), in
/// document order. This is the engine's *refresh trigger* for the retained
/// map, not the identity of the definitions: the markers are necessary but not
/// sufficient (a definition can live in a paragraph block, so block kind is
/// not a sound test), and the fold cannot prove that no definition appeared.
/// It only decides when to rebuild the map; [`definitions_map_stamp`] is what
/// slots compare.
fn definition_context_stamp(index: &BlockIndex) -> u64 {
    let mut hash = FNV_OFFSET;
    for block in index.blocks() {
        if block.may_affect_definitions() {
            hash = fold_u64(hash, block.id);
            hash = fold_u64(hash, block.content_hash);
        }
    }
    hash
}

/// Hash of the definition spans intersecting `block`, relative to the block
/// start.
///
/// Relative offsets make the value invariant under an edit that shifts the
/// block and the spans together (any edit before both), while a definition
/// added, removed or moved relative to the block changes it. Hashing absolute
/// positions instead would invalidate every slot after a definition on every
/// keystroke.
fn definition_overlap(spans: &[Range<usize>], block: &Range<usize>) -> u64 {
    let mut hash = FNV_OFFSET;
    let mut position = spans.partition_point(|span| span.end <= block.start);
    while let Some(span) = spans.get(position) {
        if span.start >= block.end {
            break;
        }
        hash = fold_u64(hash, (span.start as isize - block.start as isize) as u64);
        hash = fold_u64(hash, (span.end as isize - block.start as isize) as u64);
        position += 1;
    }
    hash
}

/// What a slot's decoration depends on for reveal: the caret's position
/// inside the block, not its absolute offset.
///
/// Decoration compares the caret against block-local node ranges and the
/// caret's document line, so a block that moves under a stationary caret must
/// be re-laid out when the caret's local position changes. `raw` is kept so
/// out-of-range carets (which `Layout` clamps for block markers) do not alias
/// in-range ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RevealKey {
    /// Caret offset relative to the block start, clamped into the document.
    local: usize,
    /// The raw caret the caller passed.
    raw: usize,
}

/// Effective reveal key of one block, or `None` when the caret cannot affect
/// it.
///
/// The caret is clamped to the document first (`Layout` clamps it for block
/// marker reveal), then tested against the block's closed byte range. The
/// closed interval is conservative at shared boundaries: both neighbours
/// rebuild.
fn reveal_key(
    index: &BlockIndex,
    position: usize,
    source: &Range<usize>,
    text_bytes: usize,
    reveal: Reveal,
) -> Option<RevealKey> {
    let raw = reveal.caret?;
    let clamped = raw.min(text_bytes);
    if source.contains(&clamped) || clamped == source.end {
        return Some(RevealKey {
            local: clamped - source.start,
            raw,
        });
    }
    let block = &index.blocks()[position];
    if !block.shared_syntax() {
        return None;
    }
    // A node or physical line can cross layout pages. Moving the caret
    // between them must update the other visible end of a marked span.
    let scope = index.logical_blocks(position);
    let start = index
        .text_buffer()
        .char_to_byte(index.blocks()[scope.start].range.start);
    let end = index
        .text_buffer()
        .char_to_byte(index.blocks()[scope.end - 1].range.end);
    (start <= clamped && clamped <= end).then(|| RevealKey {
        local: clamped.wrapping_sub(source.start),
        raw,
    })
}

/// One visual line stored block-relative: source and display offsets start at
/// the block, `y` at the block top.
#[derive(Debug, Clone, PartialEq)]
struct SlotLine {
    source: Range<usize>,
    display: Range<usize>,
    content_source: Range<usize>,
    content_display: Range<usize>,
    width: f32,
    height: f32,
    baseline: f32,
    /// Exact `f64` top inside the block.
    y: f64,
}

impl crate::hit::LineGeometry for SlotLine {
    fn source(&self) -> &Range<usize> {
        &self.source
    }

    fn display(&self) -> &Range<usize> {
        &self.display
    }

    fn content_display(&self) -> &Range<usize> {
        &self.content_display
    }
}

/// One block's retained layout.
struct BlockSlot {
    id: u64,
    content_hash: u64,
    reveal_key: Option<RevealKey>,
    definitions_stamp: u64,
    /// Context-derived metadata decoration consumes, part of the reuse key.
    leaf: BlockKind,
    containers: Vec<Container>,
    /// Relative-position hash of the definition spans intersecting the block
    /// (see [`definition_overlap`]), part of the reuse key.
    definition_overlap: u64,
    /// Absolute byte range of the block, from the index at sync time.
    source: Range<usize>,
    /// Absolute char range of the block (the index's addressing), kept so a
    /// sync can derive byte ranges from edit deltas instead of rope lookups.
    char_range: Range<usize>,
    /// Display map built block-relative: source offsets from 0, display
    /// offsets from 0. It owns the block's only retained source copy
    /// (`map.source()`).
    map: DisplayMap,
    /// Cached atoms of the map's display lines for hit testing; cleared when
    /// the slot is re-wrapped.
    atoms: AtomCache,
    lines: Vec<SlotLine>,
    /// Exact `f64` sum of the original line heights.
    height: f64,
    /// The block's text may take part in a reference definition (it contains
    /// `]:` or an unmatched `[`, see [`Block::may_affect_definitions`]); cached so
    /// a sync only
    /// rescans changed blocks.
    affects_definitions: bool,
    /// Rebuild generation: bumped whenever the slot is re-laid out, stable
    /// when reused. Two snapshots can compare it to prove identity.
    generation: u64,
}

/// Counters of one [`LayoutEngine::sync`], all duration-independent.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SyncStats {
    /// The requested width differed from the engine's.
    pub width_changed: bool,
    /// The content inset changed since the last sync
    /// ([`LayoutEngine::set_inset`]): every block was re-wrapped.
    pub inset_changed: bool,
    /// The metrics changed since the last sync ([`LayoutEngine::set_metrics`]):
    /// every block was re-measured even where its reuse key matched.
    pub metrics_changed: bool,
    /// The definitions stamp changed (every slot rebuilds).
    pub definitions_changed: bool,
    /// Blocks in the index after the sync.
    pub blocks_total: usize,
    /// Slots reused as-is (map and lines).
    pub blocks_reused: usize,
    /// Slots re-laid out because their reuse key changed.
    pub blocks_rebuilt: usize,
    /// Slots whose map was reused but whose lines were re-wrapped (a width
    /// change).
    pub blocks_rewrapped: usize,
    /// New blocks with no matching old slot.
    pub blocks_inserted: usize,
    /// Old slots with no matching new block.
    pub blocks_removed: usize,
    /// Reused slots that sit at a different block position than before.
    pub blocks_moved: usize,
    /// Visual lines before the sync.
    pub lines_before: usize,
    /// Visual lines after the sync.
    pub lines_after: usize,
    /// Lines of reused slots (unchanged by construction).
    pub lines_reused: usize,
    /// Lines of rebuilt, rewrapped or removed slots.
    pub lines_removed: usize,
    /// Lines produced by rebuilt, rewrapped or inserted slots.
    pub lines_inserted: usize,
    /// The block prefix index was rebuilt from scratch.
    pub summary_rebuilt: bool,
    /// Block heights updated in place in the prefix index.
    pub summary_updates: usize,
    /// The sync took the reparse-bounded fast path, and the block window
    /// (half-open) it audited. `None` for the general path and the idle
    /// early-outs. A test can use it to prove the bounded path ran instead of
    /// inferring it from the latency.
    pub bounded_window: Option<Range<usize>>,
}

impl SyncStats {
    /// Whether the sync did no layout work (every slot reused, summary
    /// untouched, no metric/width/definition change). A second sync with an
    /// unchanged index and request is empty.
    pub fn is_empty(&self) -> bool {
        self.blocks_rebuilt == 0
            && self.blocks_rewrapped == 0
            && self.blocks_inserted == 0
            && self.blocks_removed == 0
            && self.summary_updates == 0
            && !self.summary_rebuilt
            && !self.width_changed
            && !self.inset_changed
            && !self.metrics_changed
            && !self.definitions_changed
    }

    /// Lines inserted plus lines removed.
    pub fn lines_changed(&self) -> usize {
        self.lines_inserted + self.lines_removed
    }
}

/// Retained heap bytes of a [`LayoutEngine`] by owner, as reported by
/// [`LayoutEngine::memory_stats`].
///
/// Every field is a capacity-based byte count (elements × element size), so it
/// measures what the engine holds, not what it logically needs. `slots` covers
/// the `Vec<BlockSlot>` itself; the per-slot heap contents are the fields
/// below it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EngineMemory {
    /// The slot vector (`BlockSlot` structs).
    pub slots: usize,
    /// Per-slot container stacks.
    pub slot_containers: usize,
    /// Per-slot display map source text (the block's only retained copy).
    pub slot_map_source: usize,
    /// Display map entries.
    pub slot_map_entries: usize,
    /// Boxed widget payloads behind the display map entries (the `WidgetKind`
    /// heap and its strings).
    pub slot_map_widgets: usize,
    /// Display map lines.
    pub slot_map_lines: usize,
    /// Wrapped visual lines.
    pub slot_lines: usize,
    /// Cached atoms and stops (populated by hit testing).
    pub slot_atoms: usize,
    /// The block-height Fenwick tree plus its value array.
    pub heights: usize,
    /// Block start line prefix Fenwick tree.
    pub line_starts: usize,
    /// Block start display prefix Fenwick tree.
    pub display_starts: usize,
    /// Lazy suffix range shift Fenwick trees.
    pub shifts: usize,
    /// Retained sync scratch buffers.
    pub scratch: usize,
    /// Inline cache entry count. Its bytes are shared with live parses and
    /// are not included in [`total`](Self::total).
    pub inline_cache_entries: usize,
    /// Retained definition map storage, in bytes
    /// ([`DefinitionMap::heap_bytes`]).
    pub definitions: usize,
    /// Definition spans retained by the engine's map (a count, not bytes).
    pub definition_span_count: usize,
}

impl EngineMemory {
    /// Total bytes of the accounted fields.
    ///
    /// `inline_cache_entries` is a count, not bytes: the cache's entries are
    /// reference-counted parses shared with live consumers, so their storage
    /// cannot be attributed to the engine alone.
    pub fn total(&self) -> usize {
        self.slots
            + self.slot_containers
            + self.slot_map_source
            + self.slot_map_entries
            + self.slot_map_widgets
            + self.slot_map_lines
            + self.slot_lines
            + self.slot_atoms
            + self.heights
            + self.line_starts
            + self.display_starts
            + self.shifts
            + self.scratch
            + self.definitions
    }
}

/// A content-stable position: block id, block-relative source offset, x
/// offset.
///
/// The source offset (not a line index) is pinned so wrapped lines added or
/// removed before the anchored line do not re-point the anchor at different
/// content. An edit before the pinned offset still shifts it; without stable
/// position ids that is inherent.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayoutAnchor {
    /// Id of the block the anchored position belongs to.
    pub block: u64,
    /// Block-relative source byte offset.
    pub source: usize,
    /// Horizontal offset inside the line, preserved verbatim.
    pub offset: f32,
}

/// Where a [`LayoutAnchor`] resolved after a sync.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AnchorPosition {
    /// Current block index.
    pub block: usize,
    /// Current absolute line index.
    pub line: usize,
    /// Current absolute top of the line.
    pub y: f32,
    /// The anchor's offset, unchanged.
    pub offset: f32,
}

/// Prefix index over exact block heights (`f64`), with `f32`-rounded descent.
///
/// Same shape as [`HeightSummary`](crate::HeightSummary) but one level up: the
/// entries are block heights and the exposed prefixes are `f32` images of the
/// exact `f64` sums, so prefix comparisons round exactly once.
#[derive(Debug, Clone, Default, PartialEq)]
struct BlockHeights {
    len: usize,
    tree: Vec<f64>,
    values: Vec<f64>,
}

impl BlockHeights {
    fn len(&self) -> usize {
        self.len
    }

    fn value(&self, index: usize) -> f64 {
        self.values[index]
    }

    fn rebuild(&mut self, values: &[f64]) {
        self.rebuild_owned(values.to_vec());
    }

    fn rebuild_owned(&mut self, values: Vec<f64>) {
        self.len = values.len();
        self.values = values;
        self.tree.clear();
        self.tree.resize(self.len + 1, 0.0);
        for i in 1..=self.len {
            self.tree[i] += self.values[i - 1];
            let parent = i + (i & i.wrapping_neg());
            if parent <= self.len {
                self.tree[parent] += self.tree[i];
            }
        }
    }

    fn update(&mut self, index: usize, value: f64) {
        debug_assert!(index < self.len, "block {index} out of range");
        let delta = value - self.values[index];
        self.values[index] = value;
        let mut i = index + 1;
        while i <= self.len {
            self.tree[i] += delta;
            i += i & i.wrapping_neg();
        }
    }

    fn prefix(&self, count: usize) -> f64 {
        let mut i = count.min(self.len);
        let mut sum = 0.0;
        while i > 0 {
            sum += self.tree[i];
            i -= i & i.wrapping_neg();
        }
        sum
    }

    fn total(&self) -> f64 {
        self.prefix(self.len)
    }

    /// Largest `k` with `f32(prefix(k)) <= y`.
    fn prefix_le(&self, y: f32) -> usize {
        self.descent(|accumulated, next| ((accumulated + next) as f32) <= y)
    }

    /// Largest `k` with `f32(prefix(k)) < y`.
    fn prefix_lt(&self, y: f32) -> usize {
        self.descent(|accumulated, next| ((accumulated + next) as f32) < y)
    }

    fn descent(&self, take: impl Fn(f64, f64) -> bool) -> usize {
        if self.len == 0 {
            return 0;
        }
        let mut index = 0;
        let mut accumulated = 0.0;
        let mut bit = 1usize << (usize::BITS - 1 - self.len.leading_zeros());
        while bit > 0 {
            let next = index + bit;
            if next <= self.len && take(accumulated, self.tree[next]) {
                index = next;
                accumulated += self.tree[next];
            }
            bit >>= 1;
        }
        index
    }
}

/// Prefix index over per-block counts (visual lines or display units), with
/// point updates and order-statistic descent.
///
/// Replaces the two document-wide prefix arrays the engine used to rewrite
/// from the first changed block to the end: a same-count edit updates one
/// block in `O(log n)`, and `lines[block]` becomes `prefix(block)`.
#[derive(Debug, Clone, Default, PartialEq)]
struct BlockCounts {
    len: usize,
    tree: Vec<usize>,
    total: usize,
}

impl BlockCounts {
    fn total(&self) -> usize {
        self.total
    }

    fn rebuild(&mut self, values: impl Iterator<Item = usize>) {
        self.len = 0;
        self.total = 0;
        self.tree.clear();
        self.tree.push(0);
        for value in values {
            self.total += value;
            self.tree.push(value);
            self.len += 1;
        }
        for i in 1..=self.len {
            let parent = i + (i & i.wrapping_neg());
            if parent <= self.len {
                self.tree[parent] += self.tree[i];
            }
        }
    }

    fn add(&mut self, index: usize, delta: isize) {
        debug_assert!(index < self.len, "block {index} out of range");
        if delta == 0 {
            return;
        }
        self.total = self
            .total
            .checked_add_signed(delta)
            .expect("block count stays non-negative");
        let mut i = index + 1;
        while i <= self.len {
            self.tree[i] = self.tree[i]
                .checked_add_signed(delta)
                .expect("block count stays non-negative");
            i += i & i.wrapping_neg();
        }
    }

    fn prefix(&self, count: usize) -> usize {
        let mut i = count.min(self.len);
        let mut sum = 0usize;
        while i > 0 {
            sum += self.tree[i];
            i -= i & i.wrapping_neg();
        }
        sum
    }

    /// Largest `k` in `0..=len` with `prefix(k) <= value`.
    fn prefix_le(&self, value: usize) -> usize {
        if self.len == 0 {
            return 0;
        }
        let mut index = 0usize;
        let mut accumulated = 0usize;
        let mut bit = 1usize << (usize::BITS - 1 - self.len.leading_zeros());
        while bit > 0 {
            let next = index + bit;
            if next <= self.len {
                let next_sum = accumulated + self.tree[next];
                if next_sum <= value {
                    index = next;
                    accumulated = next_sum;
                }
            }
            bit >>= 1;
        }
        index
    }
}

/// Suffix range shifts keyed by block position: `add(index, delta)` shifts
/// every slot at position `>= index` by `delta` without touching them, and
/// `shift_at(position)` returns the accumulated delta.
///
/// Same-count edits add one byte/char delta to the untouched suffix instead of
/// rewriting every trailing slot's source range. Structural edits materialize
/// the shifts (they already rewrite the slot vector) and reset the tree.
#[derive(Debug, Clone, Default, PartialEq)]
struct RangeShifts {
    len: usize,
    tree: Vec<isize>,
    nonzero: bool,
}

impl RangeShifts {
    fn resize(&mut self, len: usize) {
        self.len = len;
        self.tree.clear();
        self.nonzero = false;
    }

    fn is_zero(&self) -> bool {
        !self.nonzero
    }

    fn add(&mut self, index: usize, delta: isize) {
        if index >= self.len || delta == 0 {
            return;
        }
        if self.tree.len() != self.len + 1 {
            self.tree.clear();
            self.tree.resize(self.len + 1, 0);
        }
        self.nonzero = true;
        let mut i = index + 1;
        while i <= self.len {
            self.tree[i] = self.tree[i].saturating_add(delta);
            i += i & i.wrapping_neg();
        }
    }

    fn shift_at(&self, position: usize) -> isize {
        if self.tree.is_empty() {
            return 0;
        }
        let mut i = position.saturating_add(1).min(self.len);
        let mut sum = 0isize;
        while i > 0 {
            sum = sum.saturating_add(self.tree[i]);
            i -= i & i.wrapping_neg();
        }
        sum
    }

    /// Cancel the accumulated shift at exactly `position`, leaving every other
    /// position's shift unchanged. A rewritten slot then stores its absolute
    /// range and the tree's shift there is zero, so the stored range can never
    /// saturate against a positive shift.
    fn reset_at(&mut self, position: usize) {
        let shift = self.shift_at(position);
        if shift != 0 {
            self.add(position, -shift);
            self.add(position + 1, shift);
        }
    }

    /// Write `prefix(1), prefix(2), ..., prefix(len)` into `out` in `O(n)`.
    fn prefixes(&self, out: &mut Vec<isize>) {
        out.clear();
        out.push(0);
        for i in 1..=self.len {
            let low = i & i.wrapping_neg();
            out.push(out[i - low].saturating_add(self.tree[i]));
        }
    }

    fn memory_bytes(&self) -> usize {
        self.tree.capacity() * std::mem::size_of::<isize>()
    }
}

fn shifted_range(range: &Range<usize>, delta: isize) -> Range<usize> {
    if delta == 0 {
        return range.clone();
    }
    range.start.saturating_add_signed(delta)..range.end.saturating_add_signed(delta)
}

/// Incremental layout over a [`BlockIndex`].
///
/// Build with [`new`](Self::new), then call [`sync`](Self::sync) after every
/// edit; [`layout`](Self::layout) reads the current layout. See the module
/// docs for the reuse contract.
pub struct LayoutEngine<M: TextMetrics = MockMetrics> {
    metrics: M,
    /// The metrics changed after the last layout ([`set_metrics`](Self::set_metrics)):
    /// the next sync re-measures every block even when nothing else changed.
    metrics_dirty: bool,
    /// A change of editor presentation also changes the task display map.
    presentation_dirty: bool,
    document_options: kern_core::DocumentOptions,
    width: f32,
    /// Horizontal inset of the content column *at the last sync*: every
    /// materialized line starts at this x and was wrapped at
    /// `content_width(width, inset)`. [`set_inset`](Self::set_inset) only
    /// stages a new value, so a [`LayoutView`] never mixes a new origin with
    /// old wrapping.
    inset: f32,
    /// The inset the next sync will apply (equal to `inset` when none is
    /// pending).
    requested_inset: f32,
    /// The staged inset differs from the synced one: the next sync re-wraps
    /// every block.
    inset_dirty: bool,
    slots: Vec<BlockSlot>,
    heights: BlockHeights,
    /// Per-block visual line counts as a prefix Fenwick tree.
    line_counts: BlockCounts,
    /// Per-block display-unit counts as a prefix Fenwick tree.
    display_counts: BlockCounts,
    /// Lazy byte shifts for suffix block source ranges.
    source_shifts: RangeShifts,
    /// Lazy char shifts for suffix block char ranges.
    char_shifts: RangeShifts,
    definitions_stamp: u64,
    /// Context fold the retained map was last reconciled against (see
    /// [`definition_context_stamp`]).
    definitions_context: u64,
    /// Retained definitions map: refreshed only when the stamp changes, so a
    /// rebuild never forces a full definition parse.
    definitions: DefinitionMap,
    /// Retained inline-parse cache: undo restores identical keys, so it turns
    /// undo/redo rebuilds into hits, and a rebuild of the same block at
    /// several reveals parses once.
    inline_cache: InlineCache,
    /// `BlockIndex::revision` at the last sync, for the O(1) idle early-out
    /// and the single-edit rebase.
    last_revision: u64,
    /// Text lengths at the last sync, for char/byte edit deltas.
    text_chars: usize,
    text_bytes: usize,
    /// Reveal of the last sync, for the idle early-out.
    last_reveal: Reveal,
    /// Slot positions whose reveal key is non-`None` at the last sync: the
    /// only blocks a caret move can affect.
    revealed: Vec<usize>,
    next_generation: u64,
    /// Scratch buffers, retained so a sync allocates nothing after the first:
    /// a fresh 16 MB of vectors per sync is milliseconds of page faults.
    scratch_old: Vec<Option<BlockSlot>>,
    scratch_heights: Vec<f64>,
    scratch_candidates: Vec<Option<usize>>,
    scratch_flags: Vec<bool>,
    scratch_shifts: Vec<isize>,
}

impl<M: TextMetrics> std::fmt::Debug for LayoutEngine<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LayoutEngine")
            .field("width", &self.width)
            .field("blocks", &self.slots.len())
            .field("lines", &self.line_count())
            .field("total_height", &self.total_height())
            .finish()
    }
}

impl LayoutEngine<MockMetrics> {
    /// Lay out `index` at `width` with deterministic monospace mock metrics.
    pub fn build(index: &BlockIndex, width: f32) -> Self {
        Self::new(index, width, MockMetrics::monospace())
    }
}

impl<M: TextMetrics> LayoutEngine<M> {
    /// An engine holding the layout of `index` at `width`, measured with
    /// `metrics`.
    ///
    /// Equivalent to an empty engine followed by one
    /// [`sync`](Self::sync) with [`Reveal::NONE`].
    pub fn new(index: &BlockIndex, width: f32, metrics: M) -> Self {
        Self::new_with_inset(index, width, metrics, 0.0)
    }

    /// [`new`](Self::new) with a content inset applied before the first sync:
    /// one layout of the column instead of a full-width layout followed by a
    /// re-wrap.
    pub fn new_with_inset(index: &BlockIndex, width: f32, metrics: M, inset: f32) -> Self {
        let mut engine = Self::empty(index, metrics, inset);
        engine.sync(index, width, Reveal::NONE);
        engine
    }

    fn empty(index: &BlockIndex, metrics: M, inset: f32) -> Self {
        let inset = sanitized_inset(inset);
        let definitions_context = definition_context_stamp(index);
        // No `]:` marker anywhere proves there is no definition: skip the
        // full-document definition parse.
        let definitions = if definitions_context == FNV_OFFSET {
            DefinitionMap::new()
        } else {
            index.definitions().clone()
        };
        let definitions_stamp = definitions_map_stamp(&definitions);
        Self {
            metrics,
            metrics_dirty: false,
            presentation_dirty: false,
            document_options: index.options(),
            width: f32::NAN,
            inset,
            requested_inset: inset,
            inset_dirty: false,
            slots: Vec::new(),
            heights: BlockHeights::default(),
            line_counts: BlockCounts::default(),
            display_counts: BlockCounts::default(),
            source_shifts: RangeShifts::default(),
            char_shifts: RangeShifts::default(),
            definitions_stamp,
            definitions_context,
            definitions,
            inline_cache: InlineCache::default(),
            // The retained map is already current for this index: the first
            // sync must not treat the prior edit as un-reconciled.
            last_revision: index.revision(),
            text_chars: 0,
            text_bytes: 0,
            last_reveal: Reveal::NONE,
            revealed: Vec::new(),
            next_generation: 1,
            scratch_old: Vec::new(),
            scratch_heights: Vec::new(),
            scratch_candidates: Vec::new(),
            scratch_flags: Vec::new(),
            scratch_shifts: Vec::new(),
        }
    }

    /// The metrics the engine measures with.
    pub fn metrics(&self) -> &M {
        &self.metrics
    }

    /// Replace the text metrics; the next sync re-measures every block.
    ///
    /// Within a presentation mode the maps are metric-independent. A change
    /// of document mode also invalidates task decoration. Otherwise use the
    /// width-change path: every slot keeps its map and is re-wrapped and
    /// re-measured with the new metrics. When both metrics report the same
    /// [`fingerprint`](TextMetrics::fingerprint) the call is a cheap no-op:
    /// the value is replaced and the next sync is idle again.
    pub fn set_metrics(&mut self, metrics: M) {
        let identical = match (self.metrics.fingerprint(), metrics.fingerprint()) {
            (Some(old), Some(new)) => old == new,
            _ => false,
        };
        self.presentation_dirty |= self.metrics.document_layout() != metrics.document_layout();
        self.metrics = metrics;
        if !identical || self.presentation_dirty {
            self.metrics_dirty = true;
        }
    }

    fn sync_options(&mut self, index: &BlockIndex) {
        if self.document_options != index.options() {
            self.document_options = index.options();
            if self.metrics.document_layout() && !index.is_source() {
                self.presentation_dirty = true;
                self.metrics_dirty = true;
            }
        }
    }

    /// The full layout width.
    pub fn width(&self) -> f32 {
        self.width
    }

    /// The horizontal content inset of the last sync (0 without one).
    ///
    /// [`set_inset`](Self::set_inset) stages a new value; it is applied by the
    /// next sync. [`LayoutView`] always reports the synced value, never the
    /// staged one.
    pub fn inset(&self) -> f32 {
        self.inset
    }

    /// Stage a content inset: the next sync re-wraps every block at
    /// `content_width(width, inset)` and every line starts at `x = inset`.
    ///
    /// Like a width change this reuses every display map - only the wrapped
    /// lines change. A non-finite or negative inset is no inset, and a value
    /// equal to the staged one is a no-op. The view keeps reporting the last
    /// synced inset until the sync runs.
    pub fn set_inset(&mut self, inset: f32) {
        let inset = sanitized_inset(inset);
        if inset != self.requested_inset {
            self.requested_inset = inset;
            self.inset_dirty = self.requested_inset != self.inset;
        }
    }

    /// Number of blocks currently laid out.
    pub fn block_count(&self) -> usize {
        self.slots.len()
    }

    /// Number of visual lines currently laid out.
    pub fn line_count(&self) -> usize {
        self.line_counts.total()
    }

    /// Current absolute byte range of block `position` (stored base plus any
    /// lazy suffix shift).
    fn source_range(&self, position: usize) -> Range<usize> {
        let slot = &self.slots[position];
        shifted_range(&slot.source, self.source_shifts.shift_at(position))
    }

    /// Current absolute char range of block `position`.
    fn char_range(&self, position: usize) -> Range<usize> {
        let slot = &self.slots[position];
        shifted_range(&slot.char_range, self.char_shifts.shift_at(position))
    }

    /// Fold every lazy suffix shift into the slots and reset the trees.
    ///
    /// Only structural edits or the general sync path call this: same-count
    /// edits keep the shifts lazy.
    fn materialize_ranges(&mut self) {
        if self.source_shifts.is_zero() && self.char_shifts.is_zero() {
            return;
        }
        let len = self.slots.len();
        let mut shifts = std::mem::take(&mut self.scratch_shifts);
        if !self.source_shifts.is_zero() {
            self.source_shifts.prefixes(&mut shifts);
            for (position, slot) in self.slots.iter_mut().enumerate() {
                let delta = shifts.get(position + 1).copied().unwrap_or(0);
                if delta != 0 {
                    slot.source = shifted_range(&slot.source, delta);
                }
            }
        }
        if !self.char_shifts.is_zero() {
            self.char_shifts.prefixes(&mut shifts);
            for (position, slot) in self.slots.iter_mut().enumerate() {
                let delta = shifts.get(position + 1).copied().unwrap_or(0);
                if delta != 0 {
                    slot.char_range = shifted_range(&slot.char_range, delta);
                }
            }
        }
        self.scratch_shifts = shifts;
        self.source_shifts.resize(len);
        self.char_shifts.resize(len);
    }

    /// Rebuild both count Fenwick trees from the current slots.
    fn rebuild_counts(&mut self) {
        self.line_counts
            .rebuild(self.slots.iter().map(|slot| slot.lines.len()));
        self.display_counts
            .rebuild(self.slots.iter().map(|slot| slot.map.display_len()));
    }

    /// Total height in pixels.
    pub fn total_height(&self) -> f32 {
        self.heights.total() as f32
    }

    /// The definitions stamp of the last sync.
    pub fn definitions_stamp(&self) -> u64 {
        self.definitions_stamp
    }

    /// Rebuild generation of block `block` (see [`BlockSlot`]'s contract):
    /// changes exactly when the block was re-laid out.
    pub fn block_generation(&self, block: usize) -> Option<u64> {
        self.slots.get(block).map(|slot| slot.generation)
    }

    /// Diagnostic byte accounting of the engine's retained heap state.
    ///
    /// Counts container capacities (not just lengths) of everything the
    /// engine keeps between syncs: slots (struct, text, display maps, wrapped
    /// lines), the block-height prefix index, the line/display prefix arrays,
    /// the scratch buffers and the retained definition map. The inline cache
    /// is reported by entry count only: its entries are shared `Arc`s owned by
    /// the cache. This is a measurement surface for memory benchmarks and
    /// regression tests, not a layout input.
    pub fn memory_stats(&self) -> EngineMemory {
        let mut stats = EngineMemory {
            slots: self.slots.capacity() * std::mem::size_of::<BlockSlot>(),
            ..EngineMemory::default()
        };
        for slot in &self.slots {
            stats.slot_containers += slot.containers.capacity() * std::mem::size_of::<Container>();
            let map = slot.map.memory_stats();
            stats.slot_map_source += map.source;
            stats.slot_map_entries += map.entries;
            stats.slot_map_widgets += map.widget_payload;
            stats.slot_map_lines += map.lines;
            stats.slot_lines += slot.lines.capacity() * std::mem::size_of::<SlotLine>();
            stats.slot_atoms += slot.atoms.heap_bytes();
        }
        stats.heights = self.heights.values.capacity() * std::mem::size_of::<f64>()
            + self.heights.tree.capacity() * std::mem::size_of::<f64>();
        stats.line_starts = self.line_counts.tree.capacity() * std::mem::size_of::<usize>();
        stats.display_starts = self.display_counts.tree.capacity() * std::mem::size_of::<usize>();
        stats.shifts = self.source_shifts.memory_bytes() + self.char_shifts.memory_bytes();
        stats.scratch = self.scratch_old.capacity() * std::mem::size_of::<Option<BlockSlot>>()
            + self.scratch_heights.capacity() * std::mem::size_of::<f64>()
            + self.scratch_candidates.capacity() * std::mem::size_of::<Option<usize>>()
            + self.scratch_flags.capacity() * std::mem::size_of::<bool>()
            + self.scratch_shifts.capacity() * std::mem::size_of::<isize>();
        stats.inline_cache_entries = self.inline_cache.len();
        stats.definitions = self.definitions.heap_bytes();
        stats.definition_span_count = self.definitions.spans().len();
        stats
    }

    /// The current layout, materialized lazily.
    pub fn layout(&self) -> LayoutView<'_, M> {
        LayoutView {
            engine: self,
            resident: None,
        }
    }

    /// Capture a content-stable anchor at absolute `line` and `offset`.
    ///
    /// The document-end position (`line == line_count`) anchors to the end of
    /// the last block. `None` for an empty document or an out-of-range line.
    pub fn anchor(&self, line: usize, offset: f32) -> Option<LayoutAnchor> {
        let view = self.layout();
        let (block, local) = match view.locate(line) {
            Some(located) => located,
            None if line == view.line_count() && !self.slots.is_empty() => {
                (self.slots.len() - 1, self.slots.last()?.lines.len() - 1)
            }
            None => return None,
        };
        let slot = &self.slots[block];
        let source = slot.lines.get(local)?.source.start;
        Some(LayoutAnchor {
            block: slot.id,
            source,
            offset,
        })
    }

    /// Resolve `anchor` against the current layout.
    ///
    /// Finds the anchored block by id and the line containing the pinned
    /// source offset (the line before it when it falls in a gap between
    /// lines). `None` when the block no longer exists. After an edit above
    /// the anchor, `y` shifts by exactly the height delta; subtracting that
    /// delta from the scroll keeps the anchored content at the same screen
    /// position.
    pub fn resolve_anchor(&self, anchor: LayoutAnchor) -> Option<AnchorPosition> {
        let block = self.slots.iter().position(|slot| slot.id == anchor.block)?;
        let slot = &self.slots[block];
        let line = slot
            .lines
            .partition_point(|line| line.source.start <= anchor.source)
            .saturating_sub(1)
            .min(slot.lines.len() - 1);
        Some(AnchorPosition {
            block,
            line: self.line_counts.prefix(block) + line,
            y: (self.heights.prefix(block) + slot.lines[line].y) as f32,
            offset: anchor.offset,
        })
    }

    /// Reconcile the engine with `index`.
    ///
    /// `index` must be the same evolving document the engine was built from
    /// (an edit applied to it), never an unrelated document: block ids
    /// restart per document and reuse is keyed by them. Debug builds check
    /// every derived byte range against the rope.
    ///
    /// `width` is the full layout width (the coordinate space lines live in);
    /// text wraps at `content_width(width, inset)` for the engine's current
    /// inset (`NaN` is treated as `0`, like [`Layout`](crate::Layout)).
    /// `reveal` is the global caret reveal the document needs. Blocks whose
    /// reuse key matches are not measured again; everything else is re-laid
    /// out. Returns the deterministic counters of the work done.
    pub fn sync(&mut self, index: &BlockIndex, width: f32, reveal: Reveal) -> SyncStats {
        self.sync_inner(index, width, reveal, None)
    }

    /// [`sync`](Self::sync) against a caller-maintained definitions map.
    ///
    /// `definitions` must be valid for `index`: the same document, with every
    /// span in the index's current byte coordinates. A caller that retains the
    /// map across edits rebases it after each one
    /// ([`DefinitionMap::rebase`]) and passes it here, so a block edit never
    /// forces [`BlockIndex::definitions`] to rebuild the whole map.
    ///
    /// The engine still detects definition changes with its definition
    /// context fold: when that changed (a definition may have been added,
    /// removed or edited), `definitions` is ignored and the map is rebuilt
    /// from the index - the one case where a rebuild is required. Otherwise
    /// `definitions` replaces the engine's retained map when the two differ
    /// (positions included), and the sync proceeds with it.
    pub fn sync_with_definitions(
        &mut self,
        index: &BlockIndex,
        width: f32,
        reveal: Reveal,
        definitions: &DefinitionMap,
    ) -> SyncStats {
        self.sync_inner(index, width, reveal, Some(definitions))
    }

    /// Incremental sync for one edit, bounded by the block index's actual
    /// reparse range (see [`BlockIndex::last_reparse_range`]).
    ///
    /// The parser proved every block outside the range unchanged (content
    /// preserved, char ranges shifted by the edit delta), so this path audits
    /// and rebuilds only the window `[reparse_start..reparse_end)`, widens it
    /// for the blocks a definition span or a caret can touch, and shifts the
    /// provably untouched suffix by the net block delta (its source ranges by
    /// the byte delta). A definitions stamp change widens the window to the
    /// whole document instead of bailing out: the retained map has already
    /// been reconciled at this point and must not be rebased twice.
    ///
    /// Returns `None` when the change is outside this path's proof - a width,
    /// metrics or inset change, several edits since the last sync, or an index
    /// that does not line up with the retained slots - so the caller runs the
    /// general path.
    #[allow(clippy::too_many_arguments)]
    fn bounded_sync(
        &mut self,
        index: &BlockIndex,
        reveal: Reveal,
        old_reveal: Reveal,
        stats: &mut SyncStats,
        wrap_width: f32,
        external_definitions: Option<&DefinitionMap>,
        scratch: &mut WrapScratch,
    ) -> Option<()> {
        if stats.width_changed || stats.inset_changed || stats.metrics_changed {
            return None;
        }
        if index.revision() != self.last_revision.wrapping_add(1) || index.last_edit().is_none() {
            return None;
        }
        let range = index.last_reparse_range()?;
        let blocks = index.blocks();
        let new_len = blocks.len();
        let old_len = self.slots.len();
        let text_buffer = index.text_buffer();
        let text_chars = index.text_buffer().len_chars();
        let text_bytes = index.text_buffer().len_bytes();
        let byte_delta = text_bytes as isize - self.text_bytes as isize;
        let char_delta = text_chars as isize - self.text_chars as isize;
        if range.start > range.end || range.end > new_len || new_len - range.end > old_len {
            return None;
        }
        // The kept suffix keeps its block count: `range.end` is its new start
        // and `old_suffix_start` its old one.
        let old_suffix_start = old_len - (new_len - range.end);
        let shift = new_len as isize - old_len as isize;
        // Boundary ids: the prefix and the kept suffix must be the slots this
        // engine retained, or the layout does not belong to this index lineage.
        if range.start > 0
            && (range.start > old_len
                || self.slots[range.start - 1].id != blocks[range.start - 1].id)
        {
            return None;
        }
        if range.end < new_len
            && (self.slots[old_suffix_start].id != blocks[range.end].id
                || self.slots[old_len - 1].id != blocks[new_len - 1].id)
        {
            return None;
        }

        // The window: the whole reparse range. Parsing is forward-only, so the
        // blocks before the edit are identical, but a restructure re-assigns
        // ids across the reparse region (the splice only preserves them when
        // the replaced and rescanned block lists line up), so the window
        // starts at the reparse start: a slot is only reused when its id still
        // matches its block.
        let mut window_start = range.start.min(new_len);
        let mut window_end = range.end;

        // Definition context: a block in the window that may hold a definition
        // can change the document-wide fold. Outside the window the retained
        // slots correspond to the new blocks one-to-one (prefix) or by the net
        // shift (suffix), so the fold reads their cached flags instead of
        // rescanning text.
        let mut relevant = false;
        for block in &blocks[window_start..window_end] {
            if block.may_affect_definitions() {
                relevant = true;
                break;
            }
        }
        if !relevant {
            for position in window_start..old_suffix_start.min(old_len) {
                if self.slots[position].affects_definitions {
                    relevant = true;
                    break;
                }
            }
        }
        let context_stamp = if relevant {
            let mut stamp = FNV_OFFSET;
            for (position, block) in blocks.iter().enumerate() {
                let flag = if position < window_start {
                    self.slots[position].affects_definitions
                } else if position >= window_end {
                    self.slots[(position as isize - shift) as usize].affects_definitions
                } else {
                    block.may_affect_definitions()
                };
                if flag {
                    stamp = fold_u64(stamp, block.id);
                    stamp = fold_u64(stamp, block.content_hash);
                }
            }
            stamp
        } else {
            self.definitions_context
        };
        // A caller-supplied map that is merely the retained one rebased by
        // this edit is not a difference. `kern-view` rebases (or rebuilds) its
        // map after every edit and hands it in, so comparing it directly with
        // the retained pre-edit map would widen every view-path sync to the
        // whole document. Two cases are explained:
        //
        // - the map is the index's own current map (the view rebuilt it from
        //   the index after a structural edit, so the index has it cached);
        // - the map is the retained map rebased by the edit envelope.
        //
        // Only a map neither explains is a genuine difference; then every slot
        // must be re-keyed.
        let external_differs = match external_definitions {
            Some(external) => {
                let is_index_map = index
                    .cached_definitions()
                    .is_some_and(|current| current == external);
                if is_index_map {
                    false
                } else {
                    let mut rebased = self.definitions.clone();
                    let explained = index
                        .last_edit()
                        .is_some_and(|edit| rebased.rebase(edit.byte_range.clone(), edit.delta()));
                    !explained || rebased != *external
                }
            }
            None => false,
        };
        let (definitions_stamp, definitions_changed) =
            self.reconcile_definitions(index, context_stamp, external_definitions);
        stats.definitions_changed = definitions_changed;
        if definitions_changed || external_differs {
            // Every reuse key embeds the definitions stamp (and the overlap is
            // map-relative): re-key every slot. The window is the whole
            // document; the suffix shift below then moves nothing.
            window_start = 0;
            window_end = new_len;
        }

        // Fold lazy suffix shifts into the slots before the audits and the
        // window rewrite: the suffix logic below applies the new edit's delta
        // eagerly when the block count changes, and the overlap audit adds the
        // edit delta to the slot's current pre-edit range.
        if shift != 0 {
            self.materialize_ranges();
        }

        // The overlap key is block-relative, so a uniform shift preserves it -
        // but a span can move relative to a block (a caller's rebased map, an
        // edit between the two) while the position-free stamp stays equal.
        // Audit the blocks a span can intersect, plus one on each side, and
        // widen the window for any disagreement. Bounded by the definitions.
        let spans = self.definitions.spans();
        let mut overlap_audit_failed = false;
        if !spans.is_empty() {
            'spans: for span in spans {
                let start = text_buffer.byte_to_char(span.start);
                let end = text_buffer.byte_to_char(span.end).max(start + 1);
                let first = blocks
                    .partition_point(|block| block.range.end <= start)
                    .saturating_sub(2);
                let last = blocks
                    .partition_point(|block| block.range.start < end)
                    .max(first)
                    .saturating_add(2)
                    .min(new_len);
                for position in first..last {
                    if window_start <= position && position < window_end {
                        continue;
                    }
                    let old = if position < window_start {
                        position
                    } else {
                        (position as isize - shift) as usize
                    };
                    let delta = if position < window_start {
                        0
                    } else {
                        byte_delta
                    };
                    let stored = self.source_range(old);
                    let start = stored.start.checked_add_signed(delta);
                    let end = stored.end.checked_add_signed(delta);
                    let source = match (start, end) {
                        (Some(start), Some(end)) => start..end,
                        _ => {
                            // Defensive: sources are in range after a real
                            // edit; if they are not, re-key everything.
                            overlap_audit_failed = true;
                            break 'spans;
                        }
                    };
                    if definition_overlap(spans, &source) != self.slots[old].definition_overlap {
                        window_start = window_start.min(position);
                        window_end = window_end.max(position + 1);
                    }
                }
            }
        }
        if overlap_audit_failed {
            window_start = 0;
            window_end = new_len;
        }

        // Caret and reveal-key blocks outside the edit window cannot be
        // reused without re-keying, but merging them into the contiguous
        // reparse window would make a click far from the edit O(span). Collect
        // them as point fixes processed after the window instead.
        let initial_window_start = window_start;
        let initial_suffix_start = old_suffix_start;
        let old_revealed = std::mem::take(&mut self.revealed);
        let mut reveal_extra: Vec<usize> = Vec::new();
        if new_len > 0 {
            for caret in [old_reveal.caret, reveal.caret].into_iter().flatten() {
                let char_offset = text_buffer.byte_to_char(caret.min(text_bytes));
                let position = blocks
                    .partition_point(|block| block.range.start <= char_offset)
                    .saturating_sub(1)
                    .min(new_len - 1);
                for extra in position.saturating_sub(1)..=(position + 1).min(new_len - 1) {
                    reveal_extra.push(extra);
                }
            }
        }
        for &position in &old_revealed {
            let mapped = if position < initial_window_start {
                Some(position)
            } else if position >= initial_suffix_start {
                position.checked_add_signed(shift)
            } else {
                None
            };
            if let Some(mapped) = mapped {
                if mapped < new_len {
                    reveal_extra.push(mapped);
                }
            }
        }
        reveal_extra.sort_unstable();
        reveal_extra.dedup();

        // The suffix boundary after every expansion: blocks from here on are
        // the old blocks shifted by `shift` positions and `byte_delta` bytes.
        let suffix_new = window_end.min(new_len);
        let suffix_old = (suffix_new as isize - shift) as usize;
        debug_assert!(suffix_old <= old_len);
        debug_assert_eq!(
            old_len - suffix_old,
            new_len - suffix_new,
            "the kept suffix keeps its block count"
        );

        let mut next_generation = self.next_generation;
        let mut inline_cache = std::mem::take(&mut self.inline_cache);
        let mut inserted_slots: Vec<BlockSlot> = Vec::new();
        let mut revealed: Vec<usize> = Vec::new();

        // Positions that exist in both the old and new document. The old slot
        // sitting at the same position is only reused when it is the same
        // block (id and content hash), so a shifted block is rebuilt, never
        // mis-reused.
        let phase_a_end = suffix_new.min(suffix_old);
        for (position, block) in blocks[window_start..phase_a_end].iter().enumerate() {
            let position = window_start + position;
            let source = index
                .block_byte_range(position)
                .expect("an indexed block has a byte range");
            let source_shift = self.source_shifts.shift_at(position);
            let char_shift = self.char_shifts.shift_at(position);
            let key = reveal_key(index, position, &source, text_bytes, reveal);
            let same_content = {
                let slot = &self.slots[position];
                slot.id == block.id && slot.content_hash == block.content_hash
            };
            // The overlap is recomputed even for unchanged content: a span can
            // move relative to an unchanged block while the position-free map
            // stamp stays equal (a caller's map, an edit between the two), and
            // this window block is the only place where that is cheap to check.
            let overlap = definition_overlap(spans, &source);
            let key_matches = {
                let slot = &self.slots[position];
                same_content
                    && slot.reveal_key == key
                    && slot.definitions_stamp == definitions_stamp
                    && slot.definition_overlap == overlap
                    && slot.leaf == block.layout_leaf()
                    && slot.containers.as_slice() == block.container_path()
            };
            if key_matches {
                if source_shift != 0 {
                    self.source_shifts.reset_at(position);
                }
                if char_shift != 0 {
                    self.char_shifts.reset_at(position);
                }
                let slot = &mut self.slots[position];
                slot.source = source.clone();
                slot.char_range = block.range.clone();
                slot.reveal_key = key;
                slot.definitions_stamp = definitions_stamp;
                slot.definition_overlap = overlap;
                if key.is_some() {
                    revealed.push(position);
                }
            } else {
                let old_lines = self.slots[position].lines.len();
                let old_display = self.slots[position].map.display_len();
                let affects = if same_content {
                    self.slots[position].affects_definitions
                } else {
                    block.may_affect_definitions()
                };
                stats.blocks_rebuilt += 1;
                stats.lines_removed += old_lines;
                let new_slot = build_slot(
                    &mut inline_cache,
                    index,
                    position,
                    &source,
                    if key.is_some() { reveal } else { Reveal::NONE },
                    key,
                    definitions_stamp,
                    affects,
                    overlap,
                    &self.definitions,
                    &self.metrics,
                    wrap_width,
                    &mut next_generation,
                    stats,
                    scratch,
                );
                let line_delta = new_slot.lines.len() as isize - old_lines as isize;
                let display_delta = new_slot.map.display_len() as isize - old_display as isize;
                if shift == 0 && self.heights.value(position) != new_slot.height {
                    self.heights.update(position, new_slot.height);
                    stats.summary_updates += 1;
                }
                if key.is_some() {
                    revealed.push(position);
                }
                self.slots[position] = new_slot;
                if source_shift != 0 {
                    self.source_shifts.reset_at(position);
                }
                if char_shift != 0 {
                    self.char_shifts.reset_at(position);
                }
                self.slots[position].source = source;
                self.slots[position].char_range = block.range.clone();
                if shift == 0 {
                    self.line_counts.add(position, line_delta);
                    self.display_counts.add(position, display_delta);
                }
            }
        }

        // Positions with no old counterpart (the reparse inserted blocks).
        for (position, block) in blocks.iter().enumerate().take(suffix_new).skip(phase_a_end) {
            debug_assert!(shift > 0, "inserted positions only exist when growing");
            let source = index
                .block_byte_range(position)
                .expect("an indexed block has a byte range");
            let key = reveal_key(index, position, &source, text_bytes, reveal);
            let overlap = definition_overlap(spans, &source);
            stats.blocks_inserted += 1;
            let new_slot = build_slot(
                &mut inline_cache,
                index,
                position,
                &source,
                if key.is_some() { reveal } else { Reveal::NONE },
                key,
                definitions_stamp,
                block.may_affect_definitions(),
                overlap,
                &self.definitions,
                &self.metrics,
                wrap_width,
                &mut next_generation,
                stats,
                scratch,
            );
            if key.is_some() {
                revealed.push(position);
            }
            inserted_slots.push(new_slot);
        }

        if shift != 0 {
            let suffix_slots: Vec<BlockSlot> = self.slots.split_off(suffix_old);
            debug_assert_eq!(suffix_slots.len(), new_len - suffix_new);
            if suffix_new < suffix_old {
                // Blocks between the new suffix start and the old one were
                // removed by the edit.
                for slot in &self.slots[suffix_new..suffix_old] {
                    stats.blocks_removed += 1;
                    stats.lines_removed += slot.lines.len();
                }
            }
            self.slots.truncate(suffix_new);
            self.slots.append(&mut inserted_slots);
            self.slots.extend(suffix_slots);
            self.source_shifts.resize(new_len);
            self.char_shifts.resize(new_len);
        }

        // The suffix is the old layout shifted: content unchanged, source
        // ranges by the byte delta, char ranges from the index. The reveal key
        // embeds the caret's local position, so a caret that moved relative to
        // the block is re-keyed (and, if it really changed, rebuilt below - a
        // safety net, since the caret blocks were expanded into the window).
        // A same-count edit records the suffix shifts in the lazy trees
        // instead and point-fixes any reveal-keyed suffix block afterwards.
        if shift != 0 {
            let mut stale_reveal: Vec<usize> = Vec::new();
            for (position, block) in blocks.iter().enumerate().take(new_len).skip(suffix_new) {
                let slot = &mut self.slots[position];
                debug_assert_eq!(slot.id, block.id, "the kept suffix stays aligned");
                if byte_delta != 0 {
                    let start = slot.source.start.checked_add_signed(byte_delta);
                    let end = slot.source.end.checked_add_signed(byte_delta);
                    slot.source = match (start, end) {
                        (Some(start), Some(end)) => start..end,
                        _ => index
                            .block_byte_range(position)
                            .expect("an indexed block has a byte range"),
                    };
                }
                slot.char_range = block.range.clone();
                if reveal_key(index, position, &slot.source, text_bytes, reveal) != slot.reveal_key
                {
                    stale_reveal.push(position);
                } else if slot.reveal_key.is_some() {
                    revealed.push(position);
                }
            }
            for position in stale_reveal {
                let source = self.slots[position].source.clone();
                let key = reveal_key(index, position, &source, text_bytes, reveal);
                let old_lines = self.slots[position].lines.len();
                let affects = self.slots[position].affects_definitions;
                let overlap = self.slots[position].definition_overlap;
                stats.blocks_rebuilt += 1;
                stats.lines_removed += old_lines;
                let new_slot = build_slot(
                    &mut inline_cache,
                    index,
                    position,
                    &source,
                    if key.is_some() { reveal } else { Reveal::NONE },
                    key,
                    definitions_stamp,
                    affects,
                    overlap,
                    &self.definitions,
                    &self.metrics,
                    wrap_width,
                    &mut next_generation,
                    stats,
                    scratch,
                );
                if key.is_some() {
                    revealed.push(position);
                }
                self.slots[position] = new_slot;
            }
        } else {
            if byte_delta != 0 {
                self.source_shifts.add(suffix_new, byte_delta);
            }
            if char_delta != 0 {
                self.char_shifts.add(suffix_new, char_delta);
            }
        }

        // Point-fix the reveal keys outside the contiguous window. With a
        // structural edit every block from the window start on is already
        // re-keyed by the window and suffix passes; with a same-count edit
        // both the prefix before the window and the lazily shifted suffix are
        // untouched except for these few caret-adjacent blocks.
        for position in reveal_extra {
            if position >= window_start && position < suffix_new {
                continue;
            }
            if shift != 0 && position >= window_start {
                continue;
            }
            let block = &blocks[position];
            let source = index
                .block_byte_range(position)
                .expect("an indexed block has a byte range");
            let key = reveal_key(index, position, &source, text_bytes, reveal);
            let slot = &self.slots[position];
            if slot.reveal_key == key {
                if key.is_some() {
                    revealed.push(position);
                }
                continue;
            }
            let old_lines = slot.lines.len();
            let old_display = slot.map.display_len();
            let affects = slot.affects_definitions;
            let overlap = slot.definition_overlap;
            let source_shift = self.source_shifts.shift_at(position);
            let char_shift = self.char_shifts.shift_at(position);
            if source_shift != 0 {
                self.source_shifts.reset_at(position);
            }
            if char_shift != 0 {
                self.char_shifts.reset_at(position);
            }
            stats.blocks_rebuilt += 1;
            stats.lines_removed += old_lines;
            let mut new_slot = build_slot(
                &mut inline_cache,
                index,
                position,
                &source,
                if key.is_some() { reveal } else { Reveal::NONE },
                key,
                definitions_stamp,
                affects,
                overlap,
                &self.definitions,
                &self.metrics,
                wrap_width,
                &mut next_generation,
                stats,
                scratch,
            );
            new_slot.source = source;
            new_slot.char_range = block.range.clone();
            let line_delta = new_slot.lines.len() as isize - old_lines as isize;
            let display_delta = new_slot.map.display_len() as isize - old_display as isize;
            if shift == 0 {
                if self.heights.value(position) != new_slot.height {
                    self.heights.update(position, new_slot.height);
                    stats.summary_updates += 1;
                }
                if line_delta != 0 {
                    self.line_counts.add(position, line_delta);
                }
                if display_delta != 0 {
                    self.display_counts.add(position, display_delta);
                }
            }
            if key.is_some() {
                revealed.push(position);
            }
            self.slots[position] = new_slot;
        }
        revealed.sort_unstable();
        revealed.dedup();

        self.next_generation = next_generation;
        self.inline_cache = inline_cache;
        self.revealed = revealed;

        if shift != 0 {
            // Structural edit: the block count changed, so rebuild the prefix
            // indexes and heights from the slots (the slot vector itself was
            // already rewritten).
            self.rebuild_counts();
            self.scratch_heights.clear();
            self.scratch_heights
                .extend(self.slots.iter().map(|slot| slot.height));
            let heights = std::mem::take(&mut self.scratch_heights);
            self.heights.rebuild(&heights);
            self.scratch_heights = heights;
            stats.summary_rebuilt = true;
            stats.blocks_moved += new_len - suffix_new;
        } else {
            debug_assert_eq!(self.source_shifts.len, new_len);
            debug_assert_eq!(self.char_shifts.len, new_len);
        }

        stats.lines_reused = stats.lines_before - stats.lines_removed;
        stats.lines_after = stats.lines_reused + stats.lines_inserted;
        stats.blocks_reused = new_len - stats.blocks_rebuilt - stats.blocks_inserted;
        stats.bounded_window = Some(window_start..window_end);
        self.last_revision = index.revision();
        self.text_chars = text_chars;
        self.text_bytes = text_bytes;

        debug_assert_eq!(self.slots.len(), new_len);
        debug_assert_eq!(self.heights.len(), new_len);
        #[cfg(debug_assertions)]
        if let Some((position, slot, block)) = self
            .slots
            .iter()
            .zip(blocks)
            .enumerate()
            .find(|&(position, (slot, block))| {
                slot.id != block.id || self.char_range(position) != block.range
            })
            .map(|(position, (slot, block))| (position, slot, block))
        {
            panic!(
                "every slot matches its block after the bounded sync: position {position} \
                 slot id {} base source {:?} base char {:?} source_shift {} char_shift {} \
                 absolute source {:?} char {:?}, block id {} range {:?}; window {window_start}..{window_end} \
                 suffix {suffix_new}/{suffix_old} shift {shift}",
                slot.id,
                slot.source,
                slot.char_range,
                self.source_shifts.shift_at(position),
                self.char_shifts.shift_at(position),
                self.source_range(position),
                self.char_range(position),
                block.id,
                block.range
            );
        }
        debug_assert_eq!(
            stats.lines_before,
            stats.lines_reused + stats.lines_removed,
            "line accounting before"
        );
        debug_assert_eq!(
            self.line_counts.total(),
            stats.lines_after,
            "line prefix matches the slots"
        );
        Some(())
    }

    /// Reveal-only in-place sync: re-key the blocks the old or new caret can
    /// touch and every block that carried a reveal key, rebuilding only the
    /// ones whose key actually changed.
    ///
    /// Only valid when the index revision and every layout request match the
    /// last sync (the caller checks): the blocks are then unchanged by the
    /// lineage contract, so no slot audit is needed. Returns `None` only for
    /// an empty document, which the general path handles.
    fn reveal_only_sync(
        &mut self,
        index: &BlockIndex,
        reveal: Reveal,
        old_reveal: Reveal,
        stats: &mut SyncStats,
        wrap_width: f32,
        scratch: &mut WrapScratch,
    ) -> Option<()> {
        let blocks = index.blocks();
        let new_len = blocks.len();
        if new_len == 0 || new_len != self.slots.len() {
            return None;
        }
        let text_buffer = index.text_buffer();
        let text_bytes = text_buffer.len_bytes();

        // The window: the blocks containing either caret (the closed interval
        // plus one neighbour for safety at block boundaries) and every block
        // that carried a reveal key at the last sync.
        let mut window_start = new_len;
        let mut window_end = 0usize;
        let mut expand = |low: usize, high: usize| {
            window_start = window_start.min(low);
            window_end = window_end.max(high.min(new_len));
        };
        for caret in [old_reveal.caret, reveal.caret].into_iter().flatten() {
            let char_offset = text_buffer.byte_to_char(caret.min(text_bytes));
            let position = blocks
                .partition_point(|block| block.range.start <= char_offset)
                .saturating_sub(1)
                .min(new_len - 1);
            expand(position.saturating_sub(1), position + 2);
        }
        for &position in &self.revealed {
            expand(position.saturating_sub(1), position + 2);
        }
        if window_start >= window_end {
            // No caret and no revealed block: nothing can have changed.
            window_start = 0;
            window_end = 0;
        }

        let mut next_generation = self.next_generation;
        let mut inline_cache = std::mem::take(&mut self.inline_cache);
        let mut revealed = std::mem::take(&mut self.revealed);
        revealed.retain(|&position| position < window_start);
        for (position, block) in blocks
            .iter()
            .enumerate()
            .take(window_end)
            .skip(window_start)
        {
            let source = index
                .block_byte_range(position)
                .expect("an indexed block has a byte range");
            let key = reveal_key(index, position, &source, text_bytes, reveal);
            if self.slots[position].reveal_key == key {
                if key.is_some() {
                    revealed.push(position);
                }
                continue;
            }
            let old_lines = self.slots[position].lines.len();
            let old_display = self.slots[position].map.display_len();
            let affects = self.slots[position].affects_definitions;
            let overlap = self.slots[position].definition_overlap;
            let definitions_stamp = self.slots[position].definitions_stamp;
            stats.blocks_rebuilt += 1;
            stats.lines_removed += old_lines;
            let mut new_slot = build_slot(
                &mut inline_cache,
                index,
                position,
                &source,
                if key.is_some() { reveal } else { Reveal::NONE },
                key,
                definitions_stamp,
                affects,
                overlap,
                &self.definitions,
                &self.metrics,
                wrap_width,
                &mut next_generation,
                stats,
                scratch,
            );
            let line_delta = new_slot.lines.len() as isize - old_lines as isize;
            let display_delta = new_slot.map.display_len() as isize - old_display as isize;
            self.source_shifts.reset_at(position);
            self.char_shifts.reset_at(position);
            new_slot.source = source;
            new_slot.char_range = block.range.clone();
            if self.slots[position].height != new_slot.height {
                self.heights.update(position, new_slot.height);
                stats.summary_updates += 1;
            }
            if line_delta != 0 {
                self.line_counts.add(position, line_delta);
            }
            if display_delta != 0 {
                self.display_counts.add(position, display_delta);
            }
            self.slots[position] = new_slot;
        }
        self.next_generation = next_generation;
        self.inline_cache = inline_cache;
        self.revealed = revealed;

        stats.blocks_reused = new_len - stats.blocks_rebuilt;
        stats.lines_reused = stats.lines_before - stats.lines_removed;
        stats.lines_after = stats.lines_reused + stats.lines_inserted;
        stats.bounded_window = Some(window_start..window_end);
        debug_assert_eq!(
            self.line_counts.total(),
            stats.lines_after,
            "line prefix matches the slots"
        );
        Some(())
    }

    fn sync_inner(
        &mut self,
        index: &BlockIndex,
        width: f32,
        reveal: Reveal,
        external_definitions: Option<&DefinitionMap>,
    ) -> SyncStats {
        let width = if width.is_nan() { 0.0 } else { width };
        let text_chars = index.text_buffer().len_chars();
        let text_bytes = index.text_buffer().len_bytes();
        let new_blocks = index.blocks();
        let new_len = new_blocks.len();

        self.sync_options(index);
        // A caller-supplied map that differs from the retained one must be
        // reconciled even when nothing else changed, so it defeats both
        // early-outs below. Full equality, not the position-free stamp: a
        // rebased map has the same identity but shifted spans, and the spans
        // are what the per-block overlap key is computed from.
        let external_is_current =
            external_definitions.map_or(true, |external| *external == self.definitions);

        // O(1) idle early-out: `revision` changes only on `apply_edit`, so an
        // unchanged revision with the same request and text sizes means the
        // slots already match the index. (Text sizes catch a swapped-in
        // document that differs in size; the lineage contract covers the
        // rest - see the module docs.)
        if external_is_current
            && !self.metrics_dirty
            && !self.inset_dirty
            && width == self.width
            && reveal == self.last_reveal
            && index.revision() == self.last_revision
            && text_chars == self.text_chars
            && text_bytes == self.text_bytes
            && new_len == self.slots.len()
        {
            let lines = self.line_count();
            return SyncStats {
                blocks_total: new_len,
                blocks_reused: new_len,
                lines_before: lines,
                lines_after: lines,
                lines_reused: lines,
                ..SyncStats::default()
            };
        }

        // Edits since the engine's last sync. A single edit with a bounded
        // reparse is handled by the fast path below; the O(n) identity scan
        // and the early-outs only need to run when no edit happened (or when
        // the fast path cannot prove the change).
        let revision_delta = index.revision().wrapping_sub(self.last_revision);
        // Idle and reveal-only early-outs: same request, same text sizes and
        // the same block count. The lineage contract (see the module docs)
        // says the blocks are unchanged when the revision is: an engine is
        // only ever synced with its own evolving document, so no per-block
        // scan is needed. A reveal change then re-keys only the caret window
        // below; anything else returns here.
        let blocks_unchanged = revision_delta == 0
            && external_is_current
            && !self.metrics_dirty
            && !self.inset_dirty
            && width == self.width
            && text_chars == self.text_chars
            && text_bytes == self.text_bytes
            && new_len == self.slots.len();
        if blocks_unchanged && reveal == self.last_reveal {
            let lines = self.line_count();
            return SyncStats {
                blocks_total: new_len,
                blocks_reused: new_len,
                lines_before: lines,
                lines_after: lines,
                lines_reused: lines,
                ..SyncStats::default()
            };
        }

        let mut stats = SyncStats {
            width_changed: width != self.width,
            inset_changed: std::mem::take(&mut self.inset_dirty),
            metrics_changed: std::mem::take(&mut self.metrics_dirty),
            ..SyncStats::default()
        };
        self.width = width;
        let presentation_changed = std::mem::take(&mut self.presentation_dirty);
        // The staged inset becomes the synced one: every line the view
        // materializes from now on belongs to the new column.
        self.inset = self.requested_inset;
        // The wrap width of the content column: the full width stays the
        // engine's coordinate space, only wrapping shrinks.
        let wrap_width = content_width(width, self.inset);
        let old_reveal = self.last_reveal;
        self.last_reveal = reveal;
        stats.blocks_total = new_len;
        stats.lines_before = self.line_count();
        let mut scratch = WrapScratch::default();

        // Reveal-only sync: no edit happened (the lineage contract), so every
        // slot still matches its block and only the blocks the caret or a
        // previous reveal key can touch are re-keyed. This is the common caret
        // move, and it stays O(window), not O(n).
        if blocks_unchanged
            && self
                .reveal_only_sync(
                    index,
                    reveal,
                    old_reveal,
                    &mut stats,
                    wrap_width,
                    &mut scratch,
                )
                .is_some()
        {
            return stats;
        }

        // One edit whose reparse the index bounded: audit and rebuild only
        // that window, then shift the untouched suffix. Anything this path
        // cannot prove returns `None` and falls through to the general path.
        if self
            .bounded_sync(
                index,
                reveal,
                old_reveal,
                &mut stats,
                wrap_width,
                external_definitions,
                &mut scratch,
            )
            .is_some()
        {
            return stats;
        }

        // The general path reads and rewrites slot ranges eagerly; fold any
        // lazy suffix shifts in first.
        self.materialize_ranges();
        let old_len = self.slots.len();

        // Common prefix/suffix by id: local edits leave almost everything
        // positionally aligned, so only the middle needs an id lookup.
        let mut prefix = 0;
        while prefix < old_len.min(new_len) && self.slots[prefix].id == new_blocks[prefix].id {
            prefix += 1;
        }
        let mut suffix = 0;
        while suffix < old_len.min(new_len) - prefix
            && self.slots[old_len - 1 - suffix].id == new_blocks[new_len - 1 - suffix].id
        {
            suffix += 1;
        }
        let mut middle: HashMap<u64, usize> = HashMap::new();
        for old_position in prefix..old_len - suffix {
            middle.insert(self.slots[old_position].id, old_position);
        }
        // Old slot index per new block, before any key check.
        let mut candidates = std::mem::take(&mut self.scratch_candidates);
        candidates.clear();
        for (position, block) in new_blocks.iter().enumerate() {
            candidates.push(if position < prefix {
                Some(position)
            } else if position >= new_len - suffix {
                Some(old_len - (new_len - position))
            } else {
                middle.get(&block.id).copied()
            });
        }

        // Byte ranges without O(n) rope lookups: outside the changed bracket
        // a block is provably before or after every edit, so exactly one
        // constant delta applies. Inside it - and when a zero char delta with
        // a nonzero byte delta cannot tell "before" from "after" - the net
        // deltas are ambiguous (several edits, or an edit inside the block)
        // and the rope is the only sound source.
        let char_delta = text_chars as isize - self.text_chars as isize;
        let byte_delta = text_bytes as isize - self.text_bytes as isize;
        self.text_chars = text_chars;
        self.text_bytes = text_bytes;
        let use_deltas = char_delta != 0 || byte_delta == 0;
        let mut first_changed = prefix;
        for (position, block) in new_blocks.iter().enumerate().take(prefix) {
            if self.slots[position].content_hash != block.content_hash {
                first_changed = position;
                break;
            }
        }
        // Fast path: the block count is unchanged, every block maps to its
        // own position, and nothing can have moved - either no edit happened
        // (a reveal move) or one edit of exactly the same char and byte length
        // did. Then no slot's source or char range can shift, so the slots are
        // updated in place: only the blocks whose reuse key changed are
        // rebuilt, and the prefix arrays are re-derived from the first change.
        // Every block outside the window is audited first. Any length-changing
        // edit takes the general path below.
        let single_edit = revision_delta == 1 && index.last_edit().is_some();
        let identity = new_len == old_len
            && self.heights.len() == new_len
            && candidates
                .iter()
                .enumerate()
                .all(|(position, candidate)| *candidate == Some(position));
        let no_shift = (revision_delta == 0 && blocks_unchanged)
            || (single_edit && char_delta == 0 && byte_delta == 0);
        if identity && no_shift {
            // A width, inset or metrics change re-wraps every block.
            let wrapping_changed =
                stats.width_changed || stats.inset_changed || stats.metrics_changed;
            let mut window_start = if wrapping_changed { 0 } else { new_len };
            let mut window_end = if wrapping_changed { new_len } else { 0 };
            let expand = |low: usize, high: usize, start: &mut usize, end: &mut usize| {
                *start = (*start).min(low);
                *end = (*end).max(high.min(new_len));
            };
            // Window of blocks the edit can touch. Every slot range is still
            // the previous sync's here, so these binary searches are exact.
            // One neighbour on each side is included for safety at block
            // boundaries.
            if single_edit {
                let edit = index.last_edit().expect("single edit has an envelope");
                let low = self
                    .slots
                    .partition_point(|slot| slot.char_range.start <= edit.char_range.start)
                    .saturating_sub(1)
                    .saturating_sub(1);
                let high = self
                    .slots
                    .partition_point(|slot| slot.char_range.start <= edit.char_range.end)
                    .min(new_len.saturating_sub(1));
                expand(low, high + 1, &mut window_start, &mut window_end);
            }

            // A definition-relevant block in the window may change the
            // definition context. The fold is order-dependent, so it is
            // recomputed exactly when that may have happened; blocks outside
            // the window keep their (id, content hash).
            let mut relevant = false;
            for (position, block) in new_blocks
                .iter()
                .enumerate()
                .take(window_end)
                .skip(window_start.min(window_end))
            {
                let slot = &self.slots[position];
                let same = slot.id == block.id && slot.content_hash == block.content_hash;
                if slot.affects_definitions || (!same && block.may_affect_definitions()) {
                    relevant = true;
                    break;
                }
            }
            let context_stamp = if relevant {
                let mut stamp = FNV_OFFSET;
                for (position, block) in new_blocks.iter().enumerate() {
                    let slot = &self.slots[position];
                    let flag = if slot.id == block.id && slot.content_hash == block.content_hash {
                        slot.affects_definitions
                    } else {
                        block.may_affect_definitions()
                    };
                    if flag {
                        stamp = fold_u64(stamp, block.id);
                        stamp = fold_u64(stamp, block.content_hash);
                    }
                }
                stamp
            } else {
                // Nothing in the window can change it.
                self.definitions_context
            };
            let external_differs =
                external_definitions.is_some_and(|external| *external != self.definitions);
            let (definitions_stamp, definitions_changed) =
                self.reconcile_definitions(index, context_stamp, external_definitions);
            stats.definitions_changed = definitions_changed;
            self.last_revision = index.revision();
            if definitions_changed || external_differs {
                // A slot's map was decorated against the old definitions map:
                // re-key and rebuild every block (the reuse key embeds the
                // global stamp).
                window_start = 0;
                window_end = new_len;
            }

            let definition_spans = self.definitions.spans();
            // Audit every slot: a slot may be reused only when it still
            // matches its block - identity, content, reveal key and the
            // definitions stamp. One edit can restructure blocks far from its
            // envelope (a fence opener swallowing lines, a list re-engaging)
            // while the block count and positional ids stay aligned, so the
            // envelope alone is not a bound on what changed. This O(n) pass
            // is; anything that fails it is pulled into the window and
            // re-keyed below. Outside the window the expected reveal key is
            // `None` (the caret blocks are expanded into the window later).
            let mut mismatched: Option<(usize, usize)> = None;
            for (position, block) in new_blocks.iter().enumerate() {
                if window_start <= position && position < window_end {
                    continue;
                }
                let slot = &self.slots[position];
                let matches = slot.id == block.id
                    && slot.content_hash == block.content_hash
                    && slot.definitions_stamp == definitions_stamp
                    && slot.reveal_key.is_none();
                if !matches {
                    mismatched = Some(match mismatched {
                        Some((low, high)) => (low.min(position), high.max(position)),
                        None => (position, position),
                    });
                }
            }
            if let Some((low, high)) = mismatched {
                window_start = window_start.min(low);
                window_end = window_end.max(high + 1);
            }

            // The definition-overlap key is block-relative, but a span
            // before the block can shift differently than the block itself
            // (the edit sits between them) while the map's stamp - position
            // free - stays equal. With definitions present, compare it per
            // slot against the now-current source and widen on mismatch.
            if !definition_spans.is_empty() {
                for position in 0..new_len {
                    if window_start <= position && position < window_end {
                        continue;
                    }
                    let slot = &self.slots[position];
                    if definition_overlap(definition_spans, &slot.source) != slot.definition_overlap
                    {
                        window_start = window_start.min(position);
                        window_end = window_end.max(position + 1);
                    }
                }
            }

            // Expand the window with the blocks containing either caret (the
            // closed interval: both neighbours at a shared boundary, plus one
            // for safety) and the blocks that carried a reveal key at the last
            // sync. Ranges are current outside the window now.
            if new_len > 0 {
                for caret in [old_reveal.caret, reveal.caret].into_iter().flatten() {
                    let char_offset = index.text_buffer().byte_to_char(caret.min(text_bytes));
                    let position = new_blocks
                        .partition_point(|block| block.range.start <= char_offset)
                        .saturating_sub(1)
                        .min(new_len - 1);
                    expand(
                        position.saturating_sub(1),
                        position + 2,
                        &mut window_start,
                        &mut window_end,
                    );
                }
            }
            for &position in &self.revealed {
                if position < new_len {
                    expand(
                        position.saturating_sub(1),
                        position + 2,
                        &mut window_start,
                        &mut window_end,
                    );
                }
            }

            let mut next_generation = self.next_generation;
            for (position, block) in new_blocks
                .iter()
                .enumerate()
                .take(window_end)
                .skip(window_start)
            {
                let source =
                    if position < first_changed && self.slots[position].char_range == block.range {
                        // Provably before every edit: nothing moved.
                        self.slots[position].source.clone()
                    } else {
                        index
                            .block_byte_range(position)
                            .expect("an indexed block has a byte range")
                    };
                debug_assert_eq!(
                    source,
                    index
                        .block_byte_range(position)
                        .expect("an indexed block has a byte range"),
                    "derived byte range must equal the rope's"
                );
                let key = reveal_key(index, position, &source, text_bytes, reveal);
                // An unaffected block decorates identically under any reveal;
                // pass the raw caret only where it can matter.
                let effective_reveal = if key.is_some() { reveal } else { Reveal::NONE };
                let same_content = self.slots[position].id == block.id
                    && self.slots[position].content_hash == block.content_hash;
                // The overlap is relative to the block start, so it only
                // changes when the block's content does: a shift moves the
                // block and the spans together.
                let overlap = if same_content {
                    self.slots[position].definition_overlap
                } else {
                    definition_overlap(definition_spans, &source)
                };
                let key_matches = !presentation_changed
                    && same_content
                    && self.slots[position].reveal_key == key
                    && self.slots[position].definitions_stamp == definitions_stamp
                    && self.slots[position].definition_overlap == overlap
                    && self.slots[position].leaf == block.layout_leaf()
                    && self.slots[position].containers.as_slice() == block.container_path();
                if key_matches
                    && !stats.width_changed
                    && !stats.inset_changed
                    && !stats.metrics_changed
                {
                    let slot = &mut self.slots[position];
                    slot.source = source;
                    slot.char_range = block.range.clone();
                    slot.reveal_key = key;
                    slot.definitions_stamp = definitions_stamp;
                    slot.definition_overlap = overlap;
                } else if key_matches {
                    // Width or metrics change: the display map does not
                    // depend on either, only the wrapped lines do.
                    stats.blocks_rewrapped += 1;
                    let lines_before = self.slots[position].lines.len();
                    stats.lines_removed += lines_before;
                    let lines = {
                        let slot = &mut self.slots[position];
                        slot.atoms.clear();
                        slot_lines(
                            &slot.map,
                            slot.map.source(),
                            &self.metrics,
                            wrap_width,
                            index,
                            position,
                            &slot.atoms,
                            &mut scratch,
                        )
                    };
                    let slot = &mut self.slots[position];
                    slot.lines = lines;
                    slot.height = slot_height(&slot.lines);
                    slot.generation = next_generation;
                    next_generation += 1;
                    slot.source = source;
                    slot.char_range = block.range.clone();
                    slot.reveal_key = key;
                    slot.definitions_stamp = definitions_stamp;
                    slot.definition_overlap = overlap;
                    stats.lines_inserted += slot.lines.len();
                    let lines_after = slot.lines.len();
                    let height = slot.height;
                    self.line_counts
                        .add(position, lines_after as isize - lines_before as isize);
                    self.heights.update(position, height);
                    stats.summary_updates += 1;
                } else {
                    stats.blocks_rebuilt += 1;
                    let old_lines = self.slots[position].lines.len();
                    let old_display = self.slots[position].map.display_len();
                    stats.lines_removed += old_lines;
                    let new_slot = build_slot(
                        &mut self.inline_cache,
                        index,
                        position,
                        &source,
                        effective_reveal,
                        key,
                        definitions_stamp,
                        if same_content {
                            self.slots[position].affects_definitions
                        } else {
                            block.may_affect_definitions()
                        },
                        overlap,
                        &self.definitions,
                        &self.metrics,
                        wrap_width,
                        &mut next_generation,
                        &mut stats,
                        &mut scratch,
                    );
                    let line_delta = new_slot.lines.len() as isize - old_lines as isize;
                    let display_delta = new_slot.map.display_len() as isize - old_display as isize;
                    if line_delta != 0 {
                        self.line_counts.add(position, line_delta);
                    }
                    if display_delta != 0 {
                        self.display_counts.add(position, display_delta);
                    }
                    self.heights.update(position, new_slot.height);
                    stats.summary_updates += 1;
                    self.slots[position] = new_slot;
                }
            }
            self.next_generation = next_generation;
            // Re-record the blocks carrying a reveal key: every stale one was
            // in the window, so the window is the complete new set.
            self.revealed.clear();
            for (position, slot) in self
                .slots
                .iter()
                .enumerate()
                .take(window_end)
                .skip(window_start)
            {
                if slot.reveal_key.is_some() {
                    self.revealed.push(position);
                }
            }
            // Every block maps to itself, so nothing was inserted or removed:
            // the untouched blocks are the complement of the changed ones.
            stats.blocks_reused = new_len - stats.blocks_rewrapped - stats.blocks_rebuilt;
            stats.lines_reused = stats.lines_before - stats.lines_removed;
            stats.lines_after = stats.lines_reused + stats.lines_inserted;
            debug_assert!(
                self.slots
                    .iter()
                    .enumerate()
                    .zip(new_blocks)
                    .all(|((position, _), block)| self.char_range(position) == block.range),
                "every slot range matches its block after sync"
            );
            debug_assert_eq!(
                stats.lines_before,
                stats.lines_reused + stats.lines_removed,
                "line accounting before"
            );
            debug_assert_eq!(
                self.line_counts.total(),
                stats.lines_after,
                "line prefix matches the slots"
            );
            self.scratch_candidates = candidates;
            return stats;
        }

        // First block after the last content change, bounded by the
        // id-aligned suffix: the byte-delta shortcut below must never apply to
        // a block that moved, which a whole-document hash scan cannot tell
        // (verification F-VF-004).
        let mut after_start = new_len - suffix;
        for offset in 0..suffix {
            let position = new_len - 1 - offset;
            let old_position = old_len - 1 - offset;
            if self.slots[old_position].content_hash != new_blocks[position].content_hash {
                after_start = position + 1;
                break;
            }
        }

        let mut old_slots = std::mem::take(&mut self.scratch_old);
        old_slots.clear();
        let mut new_slots = std::mem::take(&mut self.slots);
        old_slots.extend(new_slots.drain(..).map(Some));

        // Definition context: fold (id, content hash) over every block that may
        // hold a definition. The marker flag is kept on the slot while content
        // is unchanged and recomputed from the text only for changed blocks.
        let mut context_stamp = FNV_OFFSET;
        let mut definition_flags = std::mem::take(&mut self.scratch_flags);
        definition_flags.clear();
        for position in 0..new_len {
            let block = &new_blocks[position];
            let flag = match candidates[position]
                .and_then(|old_position| old_slots[old_position].as_ref())
            {
                Some(slot) if slot.id == block.id && slot.content_hash == block.content_hash => {
                    slot.affects_definitions
                }
                _ => block.may_affect_definitions(),
            };
            if flag {
                context_stamp = fold_u64(context_stamp, block.id);
                context_stamp = fold_u64(context_stamp, block.content_hash);
            }
            definition_flags.push(flag);
        }
        let (definitions_stamp, definitions_changed) =
            self.reconcile_definitions(index, context_stamp, external_definitions);
        stats.definitions_changed = definitions_changed;
        self.last_revision = index.revision();

        let mut heights = std::mem::take(&mut self.scratch_heights);
        heights.clear();
        let mut next_generation = self.next_generation;
        // Spans of the map this sync decorates with. The per-block overlap key
        // is relative to each block, so a uniform shift does not invalidate.
        let definition_spans = self.definitions.spans();

        for position in 0..new_len {
            let block = &new_blocks[position];
            let old = candidates[position].and_then(|old_position| old_slots[old_position].take());
            let source = match &old {
                Some(slot)
                    if slot.content_hash == block.content_hash
                        && position < first_changed
                        && slot.char_range == block.range =>
                {
                    // Provably before every edit: nothing moved.
                    slot.source.clone()
                }
                Some(slot)
                    if slot.content_hash == block.content_hash
                        && position >= after_start
                        && use_deltas
                        && slot.char_range.start.checked_add_signed(char_delta)
                            == Some(block.range.start)
                        && slot.char_range.end.checked_add_signed(char_delta)
                            == Some(block.range.end) =>
                {
                    // A shortcut, never a source of truth: the rope's range is
                    // authoritative and is used whenever the deltas disagree,
                    // in release builds too (verification F-VF-004).
                    let actual = index
                        .block_byte_range(position)
                        .expect("an indexed block has a byte range");
                    match (
                        slot.source.start.checked_add_signed(byte_delta),
                        slot.source.end.checked_add_signed(byte_delta),
                    ) {
                        (Some(start), Some(end)) if (start..end) == actual => start..end,
                        _ => actual,
                    }
                }
                // The block holding the edit, one that moved across it, or an
                // ambiguous multi-edit gap.
                _ => index
                    .block_byte_range(position)
                    .expect("an indexed block has a byte range"),
            };
            debug_assert_eq!(
                source,
                index
                    .block_byte_range(position)
                    .expect("an indexed block has a byte range"),
                "derived byte range must equal the rope's"
            );
            let key = reveal_key(index, position, &source, text_bytes, reveal);
            // An unaffected block decorates identically under any reveal; pass
            // the raw caret only where it can matter.
            let effective_reveal = if key.is_some() { reveal } else { Reveal::NONE };
            let overlap = definition_overlap(definition_spans, &source);

            let mut slot = match old {
                Some(mut old_slot) => {
                    let key_matches = !presentation_changed
                        && old_slot.id == block.id
                        && old_slot.content_hash == block.content_hash
                        && old_slot.reveal_key == key
                        && old_slot.definitions_stamp == definitions_stamp
                        && old_slot.definition_overlap == overlap
                        && old_slot.leaf == block.layout_leaf()
                        && old_slot.containers.as_slice() == block.container_path();
                    if key_matches
                        && !stats.width_changed
                        && !stats.inset_changed
                        && !stats.metrics_changed
                    {
                        stats.blocks_reused += 1;
                        stats.lines_reused += old_slot.lines.len();
                        if candidates[position] != Some(position) {
                            stats.blocks_moved += 1;
                        }
                        old_slot
                    } else if key_matches {
                        // Width or metrics change: the display map does not
                        // depend on either, only the wrapped lines do.
                        stats.blocks_rewrapped += 1;
                        stats.lines_removed += old_slot.lines.len();
                        old_slot.atoms.clear();
                        old_slot.lines = slot_lines(
                            &old_slot.map,
                            old_slot.map.source(),
                            &self.metrics,
                            wrap_width,
                            index,
                            position,
                            &old_slot.atoms,
                            &mut scratch,
                        );
                        stats.lines_inserted += old_slot.lines.len();
                        old_slot.height = slot_height(&old_slot.lines);
                        old_slot.generation = next_generation;
                        next_generation += 1;
                        old_slot
                    } else {
                        stats.blocks_rebuilt += 1;
                        stats.lines_removed += old_slot.lines.len();
                        build_slot(
                            &mut self.inline_cache,
                            index,
                            position,
                            &source,
                            effective_reveal,
                            key,
                            definitions_stamp,
                            definition_flags[position],
                            overlap,
                            &self.definitions,
                            &self.metrics,
                            wrap_width,
                            &mut next_generation,
                            &mut stats,
                            &mut scratch,
                        )
                    }
                }
                None => {
                    stats.blocks_inserted += 1;
                    build_slot(
                        &mut self.inline_cache,
                        index,
                        position,
                        &source,
                        effective_reveal,
                        key,
                        definitions_stamp,
                        definition_flags[position],
                        overlap,
                        &self.definitions,
                        &self.metrics,
                        wrap_width,
                        &mut next_generation,
                        &mut stats,
                        &mut scratch,
                    )
                }
            };
            // Keep the absolute ranges and reveal key current even when the
            // slot was reused: they are cheap metadata, not layout.
            slot.source = source;
            slot.char_range = block.range.clone();
            slot.reveal_key = key;
            slot.definitions_stamp = definitions_stamp;
            slot.definition_overlap = overlap;
            heights.push(slot.height);
            new_slots.push(slot);
        }

        for slot in old_slots.iter().flatten() {
            stats.blocks_removed += 1;
            stats.lines_removed += slot.lines.len();
        }

        self.next_generation = next_generation;
        self.slots = new_slots;
        self.revealed.clear();
        self.revealed.extend(
            self.slots
                .iter()
                .enumerate()
                .filter(|(_, slot)| slot.reveal_key.is_some())
                .map(|(position, _)| position),
        );
        stats.lines_after = self.slots.iter().map(|slot| slot.lines.len()).sum();
        debug_assert_eq!(
            stats.lines_before,
            stats.lines_reused + stats.lines_removed,
            "line accounting before"
        );
        debug_assert_eq!(
            stats.lines_after,
            stats.lines_reused + stats.lines_inserted,
            "line accounting after"
        );

        self.rebuild_counts();
        self.source_shifts.resize(new_len);
        self.char_shifts.resize(new_len);

        if heights.len() == self.heights.len() {
            for (block, &height) in heights.iter().enumerate() {
                if self.heights.value(block) != height {
                    self.heights.update(block, height);
                    stats.summary_updates += 1;
                }
            }
        } else {
            self.heights.rebuild(&heights);
            stats.summary_rebuilt = true;
        }

        self.scratch_old = old_slots;
        self.scratch_heights = heights;
        self.scratch_candidates = candidates;
        self.scratch_flags = definition_flags;
        stats
    }

    /// Reconcile the retained definition map with the document and return the
    /// new `(stamp, changed)`.
    ///
    /// `context_stamp` is the fold over every block that may hold a definition
    /// (see [`definition_context_stamp`]). The map is rebuilt only when that
    /// context changed, mirrored from a caller-supplied map when one is given,
    /// and otherwise kept in current coordinates by rebasing it across a single
    /// non-structural edit (or refreshed when that is not possible).
    fn reconcile_definitions(
        &mut self,
        index: &BlockIndex,
        context_stamp: u64,
        external_definitions: Option<&DefinitionMap>,
    ) -> (u64, bool) {
        if context_stamp != self.definitions_context {
            // The definition context changed: rebuild the retained map (and
            // with it the stamp slots key on).
            self.definitions = if context_stamp == FNV_OFFSET {
                DefinitionMap::new()
            } else {
                index.definitions().clone()
            };
        } else if let Some(external) = external_definitions {
            // The caller keeps this map rebased against the document; mirror
            // it (only when it differs) so a later plain sync starts from the
            // same state.
            if *external != self.definitions {
                self.definitions = external.clone();
            }
        } else if index.revision() != self.last_revision {
            // Plain sync after an edit: keep the retained map in current
            // coordinates. Only one edit with a known, non-structural envelope
            // can be rebased exactly; several edits or an edit carrying a line
            // break may have restructured blocks anywhere, so refresh.
            let rebased = index.revision() == self.last_revision.wrapping_add(1)
                && index.last_edit().is_some_and(|edit| {
                    if edit.changes_line_structure() {
                        return false;
                    }
                    let delta = edit.delta();
                    self.definitions.rebase(edit.byte_range.clone(), delta)
                });
            if !rebased {
                self.definitions = if context_stamp == FNV_OFFSET {
                    DefinitionMap::new()
                } else {
                    index.definitions().clone()
                };
            }
        }
        self.definitions_context = context_stamp;
        let definitions_stamp = definitions_map_stamp(&self.definitions);
        let changed = definitions_stamp != self.definitions_stamp;
        self.definitions_stamp = definitions_stamp;
        (definitions_stamp, changed)
    }
}

/// Height of a block: exact `f64` sum of its original line heights.
fn slot_height(lines: &[SlotLine]) -> f64 {
    lines
        .last()
        .map_or(0.0, |line| line.y + f64::from(line.height))
}

/// Lay out one block's lines block-relative, with exact local prefix tops.
#[allow(clippy::too_many_arguments)]
fn slot_lines<M: TextMetrics>(
    map: &DisplayMap,
    source: &str,
    metrics: &M,
    width: f32,
    index: &BlockIndex,
    position: usize,
    atoms: &AtomCache,
    scratch: &mut WrapScratch,
) -> Vec<SlotLine> {
    let block = &index.blocks()[position];
    let leaf = block.layout_leaf();
    let depth = block.container_path().len();
    let starts = block.starts_block();
    let base = metrics.block_style(leaf);
    let width = width - metrics.block_indent(depth, width);
    let block_start = map.block().start;
    let mut lines = Vec::with_capacity(map.lines().len().max(1));
    let mut y = 0.0f64;
    if map.lines().is_empty() {
        // Same synthetic line `Layout` pushes for a map with no lines: the
        // block still occupies vertical space.
        let len = map.block().len();
        let (line_height, ascent) = metrics.line_geometry(metrics.line_height(), base, true, depth);
        lines.push(SlotLine {
            source: 0..len,
            display: 0..0,
            content_source: 0..len,
            content_display: 0..0,
            width: 0.0,
            height: line_height,
            baseline: ascent,
            y: 0.0,
        });
        return lines;
    }
    if leaf == BlockKind::Table {
        if let Some(rows) = atoms.table_lines(map, metrics, width, index, position) {
            for row in rows {
                lines.push(SlotLine {
                    source: row.source.start - block_start..row.source.end - block_start,
                    content_source: row.content_source.start - block_start
                        ..row.content_source.end - block_start,
                    display: row.display,
                    content_display: row.content_display,
                    width: row.width,
                    height: row.height,
                    baseline: row.baseline,
                    y,
                });
                y += f64::from(row.height);
            }
            return lines;
        }
    }
    let callout = depth != 0 && map.callout_kind().is_some();
    for display_line in map.lines() {
        wrap_display_line_into(map, source, display_line, metrics, width, base, scratch);
        for wrapped in &scratch.wrapped {
            let (height, ascent) = if leaf == BlockKind::Table
                && metrics.document_layout()
                && wrapped.content_display.is_empty()
            {
                crate::table::divider_geometry(metrics)
            } else {
                metrics.line_geometry(
                    wrapped.height,
                    base,
                    starts && lines.is_empty() && leaf != BlockKind::SourceLine,
                    depth,
                )
            };
            let (height, ascent) = if callout {
                crate::layout::card_spacing(
                    metrics.line_height(),
                    height,
                    ascent,
                    lines.is_empty(),
                    wrapped.source.end == map.block().end,
                )
            } else {
                (height, ascent)
            };
            lines.push(SlotLine {
                source: wrapped.source.start - block_start..wrapped.source.end - block_start,
                display: wrapped.display.clone(),
                content_source: wrapped.content_source.start - block_start
                    ..wrapped.content_source.end - block_start,
                content_display: wrapped.content_display.clone(),
                width: wrapped.width,
                height,
                baseline: ascent,
                y,
            });
            y += f64::from(height);
        }
    }
    lines
}

/// Whether block `block_index` has no block-level decoration claims.
///
/// When it has none, `decorate_block` equals `decorate` on the inline parse:
/// there is no container prefix to hide, no leaf marker (heading, fence,
/// table, thematic break) and no reference-definition span intersects the
/// block. The span test is positional, not a `]:` text heuristic: a
/// multi-line label can start in this block while its `]:` is in a later one.
/// The leaf list mirrors the block-claim match in `kern_core::decoration`.
fn has_no_block_claims(
    index: &BlockIndex,
    block_index: usize,
    block_range: &Range<usize>,
    definition_spans: &[Range<usize>],
) -> bool {
    let block = &index.blocks()[block_index];
    // Spans are sorted and disjoint: skip everything ending at or before the
    // block, then only the first candidate can overlap its start.
    let first = definition_spans.partition_point(|span| span.end <= block_range.start);
    let intersects_definition = definition_spans
        .get(first)
        .is_some_and(|span| span.start < block_range.end);
    block.container_path().is_empty()
        && !block.shared_syntax()
        && !matches!(
            block.leaf,
            BlockKind::AtxHeading(_)
                | BlockKind::SetextHeading(_)
                | BlockKind::FencedCode
                | BlockKind::Table
                | BlockKind::ThematicBreak
        )
        && !intersects_definition
}

/// Build one slot from scratch (display map plus lines) and count it.
#[allow(clippy::too_many_arguments)]
fn build_slot<M: TextMetrics>(
    cache: &mut InlineCache,
    index: &BlockIndex,
    position: usize,
    source: &Range<usize>,
    reveal: Reveal,
    reveal_key: Option<RevealKey>,
    definitions_stamp: u64,
    affects_definitions: bool,
    definition_overlap: u64,
    definitions: &DefinitionMap,
    metrics: &M,
    width: f32,
    next_generation: &mut u64,
    stats: &mut SyncStats,
    scratch: &mut WrapScratch,
) -> BlockSlot {
    let block = &index.blocks()[position];
    let text = index.text_buffer().slice(block.range.clone());
    let map = block_map(
        cache,
        index,
        position,
        text,
        source,
        definitions,
        reveal,
        metrics.document_layout(),
        &mut scratch.pieces,
    );
    let atoms = AtomCache::default();
    let lines = slot_lines(
        &map,
        map.source(),
        metrics,
        width,
        index,
        position,
        &atoms,
        scratch,
    );
    stats.lines_inserted += lines.len();
    let generation = *next_generation;
    *next_generation += 1;
    BlockSlot {
        id: block.id,
        content_hash: block.content_hash,
        reveal_key,
        definitions_stamp,
        leaf: block.layout_leaf(),
        containers: block.container_path().to_vec(),
        definition_overlap,
        source: source.clone(),
        char_range: block.range.clone(),
        map,
        atoms,
        height: slot_height(&lines),
        affects_definitions,
        lines,
        generation,
    }
}

/// One block's display map in block-relative coordinates: source offsets
/// `0..len`, display offsets from 0.
///
/// The map is position-independent so it survives the block moving: a
/// consumer converts a source offset by adding the block's source start. The
/// decoration itself runs at absolute document ranges and the resulting
/// pieces are shifted into the block.
#[allow(clippy::too_many_arguments)]
fn block_map(
    cache: &mut InlineCache,
    index: &BlockIndex,
    position: usize,
    text: String,
    block_range: &Range<usize>,
    definitions: &DefinitionMap,
    reveal: Reveal,
    document_tasks: bool,
    pieces: &mut Vec<DecorationPiece>,
) -> DisplayMap {
    let block_start = block_range.start;
    if has_no_block_claims(index, position, block_range, definitions.spans()) {
        // The decoration of a block with no block-level claims is exactly its
        // inline decoration, so the retained definitions map can be used
        // without forcing `BlockIndex::definitions` to rebuild after an edit.
        let parse = cache.parse_tree_with_source(index, position, definitions, &text, block_start);
        decorate_into(&parse, block_range.clone(), reveal.caret, pieces);
    } else {
        // Block-level claims (container prefixes, leaf markers, definition
        // spans) with the retained map: no `BlockIndex::definitions` rebuild
        // on the edit path.
        decorate_block_with_source_into(
            cache,
            index,
            position,
            block_range.clone(),
            &text,
            reveal,
            definitions,
            definitions.spans(),
            pieces,
        );
    }
    if document_tasks {
        kern_core::decoration::apply_document_extensions(
            index,
            position,
            &text,
            block_start,
            definitions,
            reveal,
            pieces,
        );
    }
    for piece in pieces.iter_mut() {
        piece.range.start -= block_start;
        piece.range.end -= block_start;
    }
    let len = text.len();
    DisplayMap::from_pieces_owned(text, 0..len, pieces, 0)
}

/// A read-only, lazily materialized view of a [`LayoutEngine`].
///
/// Every accessor returns absolute document geometry computed from the
/// block-relative slots: block source ranges come from the index range, block
/// display ranges and line ranges from prefix arrays, and a line's `y` from the
/// block prefix plus its local top. Nothing absolute is stored twice.
pub struct LayoutView<'a, M: TextMetrics> {
    engine: &'a LayoutEngine<M>,
    resident: Option<(&'a BlockIndex, &'a HashMap<usize, BlockSlot>)>,
}

impl<M: TextMetrics> std::fmt::Debug for LayoutView<'_, M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LayoutView")
            .field("blocks", &self.block_count())
            .field("lines", &self.line_count())
            .field("total_height", &self.total_height())
            .finish()
    }
}

impl<'a, M: TextMetrics> LayoutView<'a, M> {
    /// Number of blocks.
    pub fn block_count(&self) -> usize {
        self.engine.heights.len()
    }

    fn slot(&self, block: usize) -> Option<&'a BlockSlot> {
        match self.resident {
            Some((_, slots)) => slots.get(&block),
            None => self.engine.slots.get(block),
        }
    }

    fn source_range(&self, block: usize) -> Range<usize> {
        match self.resident {
            Some((index, slots)) => slots.get(&block).map_or_else(
                || index.block_byte_range(block).expect("block in range"),
                |slot| slot.source.clone(),
            ),
            None => self.engine.source_range(block),
        }
    }

    /// Number of visual lines.
    pub fn line_count(&self) -> usize {
        self.engine.line_count()
    }

    /// Total height in pixels.
    pub fn total_height(&self) -> f32 {
        self.engine.heights.total() as f32
    }

    /// The metrics the layout was measured with.
    pub fn metrics(&self) -> &M {
        &self.engine.metrics
    }

    /// The horizontal content inset (0 without one): the left edge of every
    /// line box.
    pub fn inset(&self) -> f32 {
        self.engine.inset
    }

    /// The width text wraps at: `content_width(width, inset)`.
    pub fn content_width(&self) -> f32 {
        content_width(self.engine.width, self.engine.inset)
    }

    /// The document's absolute display range (UTF-16 units).
    pub fn display(&self) -> Range<usize> {
        0..self.engine.display_counts.total()
    }

    /// One visual line by flat index, in absolute document geometry.
    pub fn line(&self, line: usize) -> Option<LineBox> {
        let (block, local) = self.locate(line)?;
        let slot = self.slot(block)?;
        let slot_line = &slot.lines[local];
        let source_base = self.source_range(block).start;
        let display_base = self.engine.display_counts.prefix(block);
        let top = self.line_top(block, local);
        let end = self.line_end(block, local);
        Some(LineBox {
            block,
            line: local,
            source: source_base + slot_line.source.start..source_base + slot_line.source.end,
            display: display_base + slot_line.display.start..display_base + slot_line.display.end,
            content_source: source_base + slot_line.content_source.start
                ..source_base + slot_line.content_source.end,
            content_display: display_base + slot_line.content_display.start
                ..display_base + slot_line.content_display.end,
            x: self.engine.inset
                + self
                    .engine
                    .metrics
                    .block_indent(slot.containers.len(), self.content_width()),
            y: top,
            width: slot_line.width,
            height: end - top,
            baseline: slot_line.baseline,
        })
    }

    /// Every visual line, in document order.
    pub fn lines(&self) -> impl Iterator<Item = LineBox> + '_ {
        (0..self.line_count()).filter_map(|line| self.line(line))
    }

    /// One block's absolute geometry. For an offscreen block in a windowed
    /// editor this uses its current estimates until first measurement.
    pub fn block(&self, block: usize) -> Option<BlockLayout> {
        let Some(slot) = self.slot(block) else {
            if block >= self.block_count() {
                return None;
            }
            return Some(BlockLayout {
                block,
                source: self.source_range(block),
                display: self.engine.display_counts.prefix(block)
                    ..self.engine.display_counts.prefix(block + 1),
                lines: self.engine.line_counts.prefix(block)
                    ..self.engine.line_counts.prefix(block + 1),
                height: self.engine.heights.value(block) as f32,
            });
        };
        let base = self.engine.heights.prefix(block);
        let mut height = 0.0f32;
        for local in 0..slot.lines.len() {
            let top = (base + slot.lines[local].y) as f32;
            let next = slot.lines.get(local + 1).map_or(slot.height, |line| line.y);
            height += (base + next) as f32 - top;
        }
        let line_base = self.engine.line_counts.prefix(block);
        let display_base = self.engine.display_counts.prefix(block);
        Some(BlockLayout {
            block,
            source: self.source_range(block),
            display: display_base..display_base + slot.map.display_len(),
            lines: line_base..line_base + slot.lines.len(),
            height,
        })
    }

    /// Top of `line` (`total_height` past the end, like
    /// [`HeightSummary::y_for_line`](crate::HeightSummary::y_for_line)).
    pub fn y_for_line(&self, line: usize) -> f32 {
        match self.locate(line) {
            Some((block, local)) => self.line_top(block, local),
            None => self.total_height(),
        }
    }

    /// Top and first line of a block, or the document end. This avoids
    /// constructing a BlockLayout and walking a long block's wrapped lines
    /// just to locate a gap before it.
    pub fn block_origin(&self, block: usize) -> (f32, usize) {
        let block = block.min(self.block_count());
        (
            self.engine.heights.prefix(block) as f32,
            self.engine.line_counts.prefix(block),
        )
    }

    /// Line containing `y`, with [`HeightSummary::line_at_y`](crate::HeightSummary::line_at_y)'s clamping
    /// ([`HeightSummary::line_at_y`](crate::HeightSummary::line_at_y): below zero is the first line, at or past
    /// the total the last one, zero-height lines are skipped).
    pub fn line_at_y(&self, y: f32) -> Option<usize> {
        let count = self.line_count();
        if count == 0 {
            return None;
        }
        Some(self.count_le(y).min(count - 1))
    }

    /// Block containing vertical position `y` (clamped to the document).
    pub fn block_at_y(&self, y: f32) -> Option<usize> {
        let line = self.line_at_y(y)?;
        self.locate(line).map(|(block, _)| block)
    }

    /// Lines and blocks visible at scroll offset `scroll_y` with viewport
    /// `height`, with [`Layout::viewport`](crate::Layout::viewport)'s exact
    /// clamping and half-open ranges.
    pub fn viewport(&self, scroll_y: f32, height: f32) -> Viewport {
        let height = if height.is_nan() {
            0.0
        } else {
            height.max(0.0)
        };
        let total = self.total_height();
        let max_top = (total - height).max(0.0);
        let top = if scroll_y.is_nan() {
            0.0
        } else {
            scroll_y.clamp(0.0, max_top)
        };
        let bottom = top + height;
        let first = self.lines_before(top);
        let last = self.lines_starting_before(bottom).max(first);
        let lines = first..last.min(self.line_count());
        let blocks = if lines.is_empty() {
            let at = self.block_count();
            at..at
        } else {
            let first_block = self.locate(lines.start).map_or(0, |(block, _)| block);
            let last_block = self.locate(lines.end - 1).map_or(0, |(block, _)| block + 1);
            first_block..last_block
        };
        Viewport {
            top,
            height,
            lines,
            blocks,
        }
    }

    /// Every block's absolute geometry, in document order.
    pub fn blocks(&self) -> impl Iterator<Item = BlockLayout> + '_ {
        (0..self.block_count()).filter_map(|block| self.block(block))
    }

    /// Byte range of block `block` in the document.
    pub fn block_source_range(&self, block: usize) -> Option<Range<usize>> {
        (block < self.block_count()).then(|| self.source_range(block))
    }

    /// The block's base shaping style: the style of its block kind, which the
    /// layout applies under every inline style when it shapes the block's
    /// text (headings are bold, code blocks monospace).
    ///
    /// A paint consumer unions this with an entry's inline style to get the
    /// exact style the run was measured with.
    pub fn block_base_style(&self, block: usize) -> Option<ShapeStyle> {
        self.slot(block)
            .map(|slot| self.engine.metrics.block_style(slot.leaf))
    }

    /// Width shared by a fitted table's header and delimiter. Wrapped
    /// or irregular tables have ordinary Markdown rows and no shared width.
    pub fn table_width(&self, block: usize) -> Option<f32> {
        self.slot(block)?.atoms.table_width()
    }

    /// Interior column rules of a fitted table. All rows share one allocation.
    pub fn table_dividers(&self, block: usize) -> Option<std::rc::Rc<[f32]>> {
        self.slot(block)?.atoms.dividers()
    }

    /// Block containing `source`, with the offset clamped into that block.
    ///
    /// Gaps between blocks clamp to the end of the previous block; offsets
    /// before the first block clamp to its start, after the last to its end.
    pub fn block_at_source(&self, source: usize) -> Option<usize> {
        self.block_for_source(source).map(|(block, _)| block)
    }

    /// The block's display map rebased to absolute document coordinates.
    ///
    /// The engine stores maps block-relative so they survive a move; this view
    /// attaches the block's current absolute source and display ranges, and
    /// its offset conversions take and return absolute offsets.
    pub fn block_display_map(&self, block: usize) -> Option<BlockMap<'_>> {
        let slot = self.slot(block)?;
        let display_base = self.engine.display_counts.prefix(block);
        Some(BlockMap {
            map: &slot.map,
            source: self.source_range(block),
            display: display_base..display_base + slot.map.display_len(),
        })
    }

    /// True for a table with independently wrapped text in each column.
    pub fn table_wraps(&self, block: usize) -> bool {
        self.slot(block)
            .and_then(|slot| slot.atoms.grid())
            .and_then(|grid| grid.cells(0))
            .is_some()
    }

    /// Wrapped cell fragments of this row in source order. Only their
    /// origins change when an earlier block's length or height changes.
    pub fn cell_lines(
        &self,
        line: usize,
    ) -> Option<impl DoubleEndedIterator<Item = crate::CellLine> + '_> {
        let (block, local) = self.locate(line)?;
        let cells = self.slot(block)?.atoms.grid()?.cells(local)?;
        let row = self.line(line)?;
        let source = self.source_range(block).start;
        let display = self.engine.display_counts.prefix(block);
        Some(
            cells
                .iter()
                .map(move |cell| cell.absolute(&row, source, display)),
        )
    }

    /// Fragment at a caret, with affinity choosing the side of a soft wrap.
    pub fn cell_at(
        &self,
        line: usize,
        offset: usize,
        affinity: Affinity,
    ) -> Option<crate::CellLine> {
        let (block, local) = self.locate(line)?;
        let grid = self.slot(block)?.atoms.grid()?;
        let source = self.source_range(block).start;
        let cell = grid.cell_for_source(local, offset.saturating_sub(source), affinity)?;
        Some(cell.absolute(
            &self.line(line)?,
            source,
            self.engine.display_counts.prefix(block),
        ))
    }

    /// The caret stops of visual line `line`, in document coordinates.
    ///
    /// [`Layout::line_stops`](crate::Layout::line_stops) over the incremental
    /// slots: the line's atoms come from the per-slot cache, so repeated walks
    /// never re-shape.
    ///
    /// The returned stops are in document coordinates; the slot caches
    /// block-relative walks for hit testing, so this materializes one walk per
    /// call. The shell computes it once per visible line per frame and shares
    /// it between the find spans and the text runs.
    /// Wrapped table rows return their stops through [`Self::cell_lines`].
    pub fn line_stops(&self, line: usize) -> Option<crate::LineStops> {
        let (block, local) = self.locate(line)?;
        let slot = self.slot(block)?;
        if slot.atoms.grid().and_then(|g| g.cells(local)).is_some() {
            return None;
        }
        let local_line = self.local_line(line)?;
        // A block whose map has no lines still has one synthetic line box.
        let atoms = match slot.map.line_of_source(local_line.source.start) {
            Some(display_line) => slot.atoms.atoms(
                &slot.map,
                slot.map.source(),
                display_line,
                &self.engine.metrics,
                self.engine.metrics.block_style(slot.leaf),
            ),
            None => std::rc::Rc::new(Vec::new()),
        };
        Some(crate::LineStops::from_atoms(
            &atoms,
            &local_line,
            &self.engine.metrics,
            self.source_range(block).start,
            self.engine.display_counts.prefix(block),
        ))
    }

    /// Flat index of the line containing source `source`.
    ///
    /// The line is found by source containment (an offset at a line start
    /// belongs to the later line), so empty-display lines are reachable even
    /// when many lines share one display offset.
    pub fn line_at_source(&self, source: usize) -> Option<usize> {
        if self.line_count() == 0 {
            return None;
        }
        let (block, source) = self.block_for_source(source)?;
        let slot = self.slot(block)?;
        let local = source - self.source_range(block).start;
        let position = slot
            .lines
            .iter()
            .rposition(|line| line.source.start <= local)?;
        Some(self.engine.line_counts.prefix(block) + position)
    }

    /// Flat index of the line containing display offset `display`, with the
    /// later line winning at a shared boundary.
    ///
    /// This is [`line_at_display_with`](Self::line_at_display_with) with
    /// [`Affinity::After`].
    pub fn line_at_display(&self, display: usize) -> Option<usize> {
        self.line_at_display_with(display, Affinity::After)
    }

    /// [`line_at_display`](Self::line_at_display) with an explicit affinity.
    ///
    /// `After` takes the later line at a shared display offset, `Before` the
    /// earliest line ending there.
    pub fn line_at_display_with(&self, display: usize, affinity: Affinity) -> Option<usize> {
        if self.line_count() == 0 {
            return None;
        }
        let block = self
            .engine
            .display_counts
            .prefix_le(display)
            .min(self.block_count() - 1);
        let base = self.engine.display_counts.prefix(block);
        let slot = self.slot(block)?;
        let local = slot
            .lines
            .partition_point(|line| base + line.display.start <= display)
            .saturating_sub(1);
        let mut index = self.engine.line_counts.prefix(block) + local;
        if affinity == Affinity::Before {
            while index > 0 && self.line(index - 1).map(|line| line.display.end) == Some(display) {
                index -= 1;
            }
        }
        Some(index)
    }

    /// Display offset (UTF-16 units) of source `source`, Before affinity.
    pub fn display_at_source(&self, source: usize) -> Option<usize> {
        let (block, source) = self.block_for_source(source)?;
        let slot = self.slot(block)?;
        Some(
            self.engine.display_counts.prefix(block)
                + slot
                    .map
                    .source_to_display(source - self.source_range(block).start, Affinity::Before),
        )
    }

    /// Caret rectangle for source `source` (Before affinity), like
    /// [`Layout::caret_rect`](crate::Layout::caret_rect).
    pub fn caret_rect(&self, source: usize) -> Option<Rect> {
        self.caret_rect_with(source, Affinity::Before)
    }

    /// [`caret_rect`](Self::caret_rect) with an explicit affinity.
    pub fn caret_rect_with(&self, source: usize, affinity: Affinity) -> Option<Rect> {
        if self.line_count() == 0 {
            return None;
        }
        let (block, source) = self.block_for_source(source)?;
        let slot = self.slot(block)?;
        let local_source = source - self.source_range(block).start;
        let display = slot.map.source_to_display(local_source, affinity);
        let display = slot.map.normalize_caret_position(display);
        let line_index = self.caret_line(block, local_source, affinity)?;
        let line = self.local_line(line_index)?;
        if let Some(rect) = slot
            .atoms
            .grid()
            .and_then(|g| g.caret(&line, local_source, display, affinity, &self.engine.metrics))
        {
            return Some(rect);
        }
        // Local line index: the slot cache is cleared on re-wrap, and the
        // stops are block-relative, so a moved slot still hits.
        let key = line_index - self.engine.line_counts.prefix(block);
        let stops = crate::hit::cached_stops(
            &slot.atoms,
            &slot.map,
            slot.map.source(),
            line.source.start,
            key,
            &line,
            &self.engine.metrics,
            self.engine.metrics.block_style(slot.leaf),
        )?;
        let x = stops.x_at_with(display, affinity);
        Some(crate::hit::text_caret(
            &line,
            x,
            &self.engine.metrics,
            self.engine.metrics.block_style(slot.leaf),
        ))
    }

    /// Source offset of the caret nearest to `point` (Before affinity), like
    /// [`Layout::offset_at_point`](crate::Layout::offset_at_point).
    pub fn offset_at_point(&self, point: Point) -> Option<usize> {
        self.offset_at_point_with(point, Affinity::Before)
    }

    /// [`offset_at_point`](Self::offset_at_point) with an explicit affinity.
    pub fn offset_at_point_with(&self, point: Point, affinity: Affinity) -> Option<usize> {
        let line_index = self.line_at_y(point.y)?;
        let line = self.local_line(line_index)?;
        let slot = self.slot(line.block)?;
        if let Some(offset) = slot
            .atoms
            .grid()
            .and_then(|g| g.hit(&line, point, affinity, &slot.map))
        {
            return Some(offset + self.source_range(line.block).start);
        }
        // Sanitized so a malformed metrics cannot make the clamp panic.
        let max_x = if line.width.is_nan() {
            0.0
        } else {
            line.width.max(0.0)
        };
        // The line starts at `line.x` (the content inset): a click in the
        // margin clamps to the line's start/end, never to a pen x of it.
        let x = if point.x.is_nan() {
            0.0
        } else {
            (point.x - line.x).clamp(0.0, max_x)
        };
        let key = line_index - self.engine.line_counts.prefix(line.block);
        let stops = crate::hit::cached_stops(
            &slot.atoms,
            &slot.map,
            slot.map.source(),
            line.source.start,
            key,
            &line,
            &self.engine.metrics,
            self.engine.metrics.block_style(slot.leaf),
        )?;
        let display = stops.nearest_display(x, affinity)?;
        let source = slot.map.display_to_source_with(display, affinity);
        Some(source.clamp(line.source.start, line.source.end) + self.source_range(line.block).start)
    }

    /// Rebuild generation of block `block` (see
    /// [`LayoutEngine::block_generation`]).
    pub fn block_generation(&self, block: usize) -> Option<u64> {
        self.slot(block).map(|slot| slot.generation)
    }

    /// Block containing `source`, with the offset clamped into it.
    fn block_for_source(&self, source: usize) -> Option<(usize, usize)> {
        let len = self.block_count();
        if len == 0 {
            return None;
        }
        if let Some((index, _)) = self.resident {
            let pos = index.text_buffer().byte_to_char(source);
            let block = index
                .blocks()
                .partition_point(|b| b.range.start <= pos)
                .saturating_sub(1);
            let range = self.source_range(block);
            return Some((block, source.clamp(range.start, range.end)));
        }
        // The lazy suffix shifts make the stored base starts non-monotonic;
        // query the effective starts (O(log^2 n), still tiny next to a walk).
        let mut low = 0usize;
        let mut high = len;
        while low < high {
            let mid = low + (high - low) / 2;
            if self.source_range(mid).start <= source {
                low = mid + 1;
            } else {
                high = mid;
            }
        }
        let index = low.saturating_sub(1).min(len - 1);
        let range = self.source_range(index);
        Some((index, source.clamp(range.start, range.end)))
    }

    /// Visual line owning `source` (block-relative) inside `block`.
    fn caret_line(&self, block: usize, source: usize, affinity: Affinity) -> Option<usize> {
        let position = crate::hit::caret_line_among(&self.slot(block)?.lines, source, affinity)?;
        Some(self.engine.line_counts.prefix(block) + position)
    }

    /// One line with source and display ranges rebased to the block.
    fn local_line(&self, line: usize) -> Option<LineBox> {
        let (block, local) = self.locate(line)?;
        let source_base = self.source_range(block).start;
        let display_base = self.engine.display_counts.prefix(block);
        let absolute = self.line(line)?;
        Some(LineBox {
            block,
            line: local,
            source: absolute.source.start - source_base..absolute.source.end - source_base,
            display: absolute.display.start - display_base..absolute.display.end - display_base,
            content_source: absolute.content_source.start - source_base
                ..absolute.content_source.end - source_base,
            content_display: absolute.content_display.start - display_base
                ..absolute.content_display.end - display_base,
            x: absolute.x,
            y: absolute.y,
            width: absolute.width,
            height: absolute.height,
            baseline: absolute.baseline,
        })
    }

    /// `(block, line inside block)` of an absolute line.
    fn locate(&self, line: usize) -> Option<(usize, usize)> {
        if line >= self.line_count() {
            return None;
        }
        let block = self.engine.line_counts.prefix_le(line);
        Some((block, line - self.engine.line_counts.prefix(block)))
    }

    fn block_prefix(&self, block: usize) -> f64 {
        self.engine.heights.prefix(block)
    }

    fn line_top(&self, block: usize, local: usize) -> f32 {
        let y = self.slot(block).map_or(0.0, |slot| slot.lines[local].y);
        (self.block_prefix(block) + y) as f32
    }

    fn line_end(&self, block: usize, local: usize) -> f32 {
        let Some(slot) = self.slot(block) else {
            return self.block_prefix(block + 1) as f32;
        };
        let next = slot.lines.get(local + 1).map_or(slot.height, |line| line.y);
        (self.block_prefix(block) + next) as f32
    }

    /// Number of lines `k` with `f32(top(k)) <= y`: the largest such `k`.
    fn count_le(&self, y: f32) -> usize {
        let blocks = self.block_count();
        if blocks == 0 {
            return 0;
        }
        let block = self.engine.heights.prefix_le(y);
        if block >= blocks {
            return self.line_count();
        }
        let base = self.block_prefix(block);
        let mut last = 0;
        let Some(slot) = self.slot(block) else {
            return self.engine.line_counts.prefix(block);
        };
        for (line, slot_line) in slot.lines.iter().enumerate() {
            if ((base + slot_line.y) as f32) <= y {
                last = line;
            } else {
                break;
            }
        }
        self.engine.line_counts.prefix(block) + last
    }

    /// Number of lines `k` with `f32(top(k)) < y`: the largest such `k`.
    fn count_lt(&self, y: f32) -> usize {
        let blocks = self.block_count();
        if blocks == 0 {
            return 0;
        }
        let block = self.engine.heights.prefix_lt(y);
        if block >= blocks {
            return self.line_count();
        }
        let base = self.block_prefix(block);
        let mut last = 0;
        let Some(slot) = self.slot(block) else {
            return self.engine.line_counts.prefix(block);
        };
        for (line, slot_line) in slot.lines.iter().enumerate() {
            if ((base + slot_line.y) as f32) < y {
                last = line;
            } else {
                break;
            }
        }
        self.engine.line_counts.prefix(block) + last
    }

    fn lines_before(&self, y: f32) -> usize {
        self.count_le(y).min(self.line_count())
    }

    fn lines_starting_before(&self, y: f32) -> usize {
        if y <= 0.0 || y.is_nan() {
            return 0;
        }
        (self.count_lt(y) + 1).min(self.line_count())
    }
}

/// A block's display map rebased to absolute document coordinates.
///
/// The engine stores maps block-relative (source `0..len`, display from 0) so
/// they stay valid when the block moves. This view carries the block's current
/// absolute ranges: [`source_to_display`](Self::source_to_display) and the
/// `display_to_source*` methods take and return absolute offsets. Structural
/// accessors ([`entries`](Self::entries), [`lines`](Self::lines)) stay in the
/// map's own block-relative coordinates.
#[derive(Debug, Clone)]
pub struct BlockMap<'a> {
    map: &'a DisplayMap,
    source: Range<usize>,
    display: Range<usize>,
}

impl BlockMap<'_> {
    /// The current alert style, if the quoted paragraph has a hidden tag.
    pub fn callout_kind(&self) -> Option<kern_core::CalloutKind> {
        self.map.callout_kind()
    }

    /// Already materialized UTF-8 source. Display entries index this
    /// string directly. A viewport can paint its clusters without rope
    /// lookups or one allocation per glyph.
    pub fn source_text(&self) -> &str {
        self.map.source()
    }

    /// The block's absolute source range.
    pub fn block(&self) -> Range<usize> {
        self.source.clone()
    }

    /// The block's absolute display range (UTF-16 units).
    pub fn display(&self) -> Range<usize> {
        self.display.clone()
    }

    /// Display length of the block (UTF-16 units).
    pub fn display_len(&self) -> usize {
        self.map.display_len()
    }

    /// Absolute display offset of absolute source `source` (clamped into the
    /// block), with the display map's affinity rules.
    pub fn source_to_display(&self, source: usize, affinity: Affinity) -> usize {
        let local = source
            .saturating_sub(self.source.start)
            .min(self.source.len());
        self.display.start + self.map.source_to_display(local, affinity)
    }

    /// Absolute source offset of absolute display `display` (clamped into the
    /// block), Before affinity.
    pub fn display_to_source(&self, display: usize) -> usize {
        self.source.start + self.map.display_to_source(self.local_display(display))
    }

    /// [`display_to_source`](Self::display_to_source) with an explicit
    /// affinity.
    pub fn display_to_source_with(&self, display: usize, affinity: Affinity) -> usize {
        self.source.start
            + self
                .map
                .display_to_source_with(self.local_display(display), affinity)
    }

    /// Whether absolute display `display` is a caret position.
    pub fn is_caret_position(&self, display: usize) -> bool {
        self.map.is_caret_position(self.local_display(display))
    }

    /// Absolute display offset snapped to the nearest legal caret position.
    pub fn normalize_caret_position(&self, display: usize) -> usize {
        self.display.start
            + self
                .map
                .normalize_caret_position(self.local_display(display))
    }

    /// Display lines, in block-relative display offsets.
    pub fn lines(&self) -> &[DisplayLine] {
        self.map.lines()
    }

    /// Display entries, in block-relative source offsets.
    pub fn entries(&self) -> &[DisplayEntry] {
        self.map.entries()
    }

    /// Index of the display entry containing absolute source `source` (the
    /// last entry for the block end), or `None` for an empty block.
    pub fn entry_at_source(&self, source: usize) -> Option<usize> {
        self.map.entry_at_source(self.local_source(source))
    }

    /// Display line containing absolute source `source`.
    pub fn line_of_source(&self, source: usize) -> Option<usize> {
        self.map.line_of_source(self.local_source(source))
    }

    /// Absolute display range of absolute source `range`.
    ///
    /// The start takes the smallest preimage and the end takes
    /// `end_affinity`, exactly like
    /// [`DisplayMap::source_range_to_display`](kern_core::DisplayMap::source_range_to_display).
    pub fn source_range_to_display(
        &self,
        range: Range<usize>,
        end_affinity: Affinity,
    ) -> Range<usize> {
        let local = self.local_source(range.start)..self.local_source(range.end);
        let display = self.map.source_range_to_display(local, end_affinity);
        self.display.start + display.start..self.display.start + display.end
    }

    /// The visible text of the block as the display map defines it.
    pub fn display_text(&self) -> String {
        self.map.display_text()
    }

    fn local_display(&self, display: usize) -> usize {
        display
            .saturating_sub(self.display.start)
            .min(self.map.display_len())
    }

    fn local_source(&self, source: usize) -> usize {
        source
            .saturating_sub(self.source.start)
            .min(self.source.len())
    }
}
