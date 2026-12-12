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
//! # Numeric model
//!
//! Slots store original line heights (the metrics' `line_height`) and exact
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
    decorate, decorate_block_with_definitions, Affinity, BlockIndex, BlockKind, Container,
    DecorationPiece, DefinitionMap, DisplayEntry, DisplayLine, DisplayMap, InlineCache, Reveal,
};

use crate::geometry::{Point, Rect};
use crate::layout::{
    content_width, sanitized_inset, wrap_display_line, AtomCache, BlockLayout, LineBox, Viewport,
    CARET_WIDTH,
};
use crate::metrics::{MockMetrics, ShapeStyle, TextMetrics};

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
        let text = index.text_buffer().slice(block.range.clone());
        if may_affect_definitions(&text) {
            hash = fold_u64(hash, block.id);
            hash = fold_u64(hash, block.content_hash);
        }
    }
    hash
}

/// Whether `text` may take part in a reference definition: it contains the
/// `]:` marker every definition has, or it has an unmatched `[` label opener
/// (more `[` than `]`) that can pair with a closer in a later block.
///
/// A multi-line label opens in one block and closes in another, so a
/// balanced `[x]` in this block (an inline link or a reference use) is not
/// enough to make the block definition-relevant - folding every `[` block
/// would rebuild the map on every keystroke inside ordinary links.
fn may_affect_definitions(text: &str) -> bool {
    if text.contains("]:") {
        return true;
    }
    let mut depth: usize = 0;
    for byte in text.bytes() {
        match byte {
            b'[' => depth += 1,
            b']' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    depth > 0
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
fn reveal_key(source: &Range<usize>, text_bytes: usize, reveal: Reveal) -> Option<RevealKey> {
    let raw = reveal.caret?;
    let clamped = raw.min(text_bytes);
    (source.start <= clamped && clamped <= source.end).then(|| RevealKey {
        local: clamped - source.start,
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
    /// The block's source text.
    text: String,
    /// Display map built block-relative: source offsets from 0, display
    /// offsets from 0.
    map: DisplayMap,
    /// Cached atoms of the map's display lines for hit testing; cleared when
    /// the slot is re-wrapped.
    atoms: AtomCache,
    lines: Vec<SlotLine>,
    /// Exact `f64` sum of the original line heights.
    height: f64,
    /// The block's text may take part in a reference definition (it contains
    /// `]:` or `[`, see [`may_affect_definitions`]); cached so a sync only
    /// rescans changed blocks.
    affects_definitions: bool,
    /// Rebuild generation: bumped whenever the slot is re-laid out, stable
    /// when reused. Two snapshots can compare it to prove identity.
    generation: u64,
}

/// Counters of one [`LayoutEngine::sync`], all duration-independent.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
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
        self.len = values.len();
        self.values = values.to_vec();
        self.tree = vec![0.0; self.len + 1];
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
    /// Block start line indices; `line_starts[block]` is the first flat line,
    /// `line_starts[block_count]` the line count.
    line_starts: Vec<usize>,
    /// Block start display offsets; `display_starts[block_count]` is the
    /// document display length.
    display_starts: Vec<usize>,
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
    next_generation: u64,
    /// Scratch buffers, retained so a sync allocates nothing after the first:
    /// a fresh 16 MB of vectors per sync is milliseconds of page faults.
    scratch_old: Vec<Option<BlockSlot>>,
    scratch_heights: Vec<f64>,
    scratch_candidates: Vec<Option<usize>>,
    scratch_flags: Vec<bool>,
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
        let mut engine = Self {
            metrics,
            metrics_dirty: false,
            width: f32::NAN,
            inset,
            requested_inset: inset,
            inset_dirty: false,
            slots: Vec::new(),
            heights: BlockHeights::default(),
            line_starts: vec![0],
            display_starts: vec![0],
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
            next_generation: 1,
            scratch_old: Vec::new(),
            scratch_heights: Vec::new(),
            scratch_candidates: Vec::new(),
            scratch_flags: Vec::new(),
        };
        engine.sync(index, width, Reveal::NONE);
        engine
    }

    /// The metrics the engine measures with.
    pub fn metrics(&self) -> &M {
        &self.metrics
    }

    /// Replace the text metrics; the next sync re-measures every block.
    ///
    /// The display maps are metric-independent, so the re-layout takes the
    /// width-change path: every slot keeps its map and is re-wrapped and
    /// re-measured with the new metrics. When both metrics report the same
    /// [`fingerprint`](TextMetrics::fingerprint) the call is a cheap no-op:
    /// the value is replaced and the next sync is idle again.
    pub fn set_metrics(&mut self, metrics: M) {
        let identical = match (self.metrics.fingerprint(), metrics.fingerprint()) {
            (Some(old), Some(new)) => old == new,
            _ => false,
        };
        self.metrics = metrics;
        if !identical {
            self.metrics_dirty = true;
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
        self.line_starts.last().copied().unwrap_or(0)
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

    /// The current layout, materialized lazily.
    pub fn layout(&self) -> LayoutView<'_, M> {
        LayoutView { engine: self }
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
            line: self.line_starts[block] + line,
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

        // Idle early-out: same request, same text sizes and every block
        // unchanged in place. The scan is O(n) but allocation- and
        // measurement-free, unlike the full path below.
        if external_is_current
            && !self.metrics_dirty
            && !self.inset_dirty
            && width == self.width
            && reveal == self.last_reveal
            && text_chars == self.text_chars
            && text_bytes == self.text_bytes
            && new_len == self.slots.len()
            && self.slots.iter().zip(new_blocks).all(|(slot, block)| {
                slot.id == block.id
                    && slot.content_hash == block.content_hash
                    && slot.char_range == block.range
            })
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

        let mut stats = SyncStats {
            width_changed: width != self.width,
            inset_changed: std::mem::take(&mut self.inset_dirty),
            metrics_changed: std::mem::take(&mut self.metrics_dirty),
            ..SyncStats::default()
        };
        self.width = width;
        // The staged inset becomes the synced one: every line the view
        // materializes from now on belongs to the new column.
        self.inset = self.requested_inset;
        // The wrap width of the content column: the full width stays the
        // engine's coordinate space, only wrapping shrinks.
        let wrap_width = content_width(width, self.inset);
        self.last_reveal = reveal;

        let old_len = self.slots.len();
        stats.blocks_total = new_len;
        stats.lines_before = self.line_count();

        let mut old_slots = std::mem::take(&mut self.scratch_old);
        old_slots.clear();
        let mut new_slots = std::mem::take(&mut self.slots);
        old_slots.extend(new_slots.drain(..).map(Some));

        // Common prefix/suffix by id: local edits leave almost everything
        // positionally aligned, so only the middle needs an id lookup.
        let mut prefix = 0;
        while prefix < old_len.min(new_len)
            && old_slots[prefix].as_ref().map(|slot| slot.id) == Some(new_blocks[prefix].id)
        {
            prefix += 1;
        }
        let mut suffix = 0;
        while suffix < old_len.min(new_len) - prefix
            && old_slots[old_len - 1 - suffix].as_ref().map(|slot| slot.id)
                == Some(new_blocks[new_len - 1 - suffix].id)
        {
            suffix += 1;
        }
        let mut middle: HashMap<u64, usize> = HashMap::new();
        for (old_position, slot) in old_slots
            .iter()
            .enumerate()
            .take(old_len - suffix)
            .skip(prefix)
        {
            if let Some(slot) = slot {
                middle.insert(slot.id, old_position);
            }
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
            if old_slots[position].as_ref().map(|slot| slot.content_hash)
                != Some(block.content_hash)
            {
                first_changed = position;
                break;
            }
        }
        let mut after_start = new_len - suffix;
        for offset in 0..suffix {
            let position = new_len - 1 - offset;
            let old_position = old_len - 1 - offset;
            if old_slots[old_position]
                .as_ref()
                .map(|slot| slot.content_hash)
                != Some(new_blocks[position].content_hash)
            {
                after_start = position + 1;
                break;
            }
        }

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
                _ => may_affect_definitions(&index.text_buffer().slice(block.range.clone())),
            };
            if flag {
                context_stamp = fold_u64(context_stamp, block.id);
                context_stamp = fold_u64(context_stamp, block.content_hash);
            }
            definition_flags.push(flag);
        }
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
        stats.definitions_changed = definitions_stamp != self.definitions_stamp;
        self.definitions_stamp = definitions_stamp;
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
                    // Provably after every edit: exactly the deltas away.
                    match (
                        slot.source.start.checked_add_signed(byte_delta),
                        slot.source.end.checked_add_signed(byte_delta),
                    ) {
                        (Some(start), Some(end)) => start..end,
                        _ => index
                            .block_byte_range(position)
                            .expect("an indexed block has a byte range"),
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
            let key = reveal_key(&source, text_bytes, reveal);
            // An unaffected block decorates identically under any reveal; pass
            // the raw caret only where it can matter.
            let effective_reveal = if key.is_some() { reveal } else { Reveal::NONE };
            let overlap = definition_overlap(definition_spans, &source);

            let mut slot = match old {
                Some(mut old_slot) => {
                    let key_matches = old_slot.id == block.id
                        && old_slot.content_hash == block.content_hash
                        && old_slot.reveal_key == key
                        && old_slot.definitions_stamp == definitions_stamp
                        && old_slot.definition_overlap == overlap
                        && old_slot.leaf == block.leaf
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
                            &old_slot.text,
                            &self.metrics,
                            wrap_width,
                            self.metrics.line_height(),
                            self.metrics.ascent(),
                            ShapeStyle::from_block(old_slot.leaf),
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

        self.line_starts.clear();
        self.line_starts.push(0);
        self.display_starts.clear();
        self.display_starts.push(0);
        for slot in &self.slots {
            let lines = self.line_starts.last().copied().unwrap_or(0);
            self.line_starts.push(lines + slot.lines.len());
            let display = self.display_starts.last().copied().unwrap_or(0);
            self.display_starts.push(display + slot.map.display_len());
        }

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
}

/// Height of a block: exact `f64` sum of its original line heights.
fn slot_height(lines: &[SlotLine]) -> f64 {
    lines
        .last()
        .map_or(0.0, |line| line.y + f64::from(line.height))
}

/// Lay out one block's lines block-relative, with exact local prefix tops.
fn slot_lines<M: TextMetrics>(
    map: &DisplayMap,
    source: &str,
    metrics: &M,
    width: f32,
    line_height: f32,
    ascent: f32,
    base: ShapeStyle,
) -> Vec<SlotLine> {
    let block_start = map.block().start;
    let mut lines = Vec::new();
    let mut y = 0.0f64;
    if map.lines().is_empty() {
        // Same synthetic line `Layout` pushes for a map with no lines: the
        // block still occupies vertical space.
        let len = map.block().len();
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
    for display_line in map.lines() {
        for wrapped in wrap_display_line(map, source, display_line, metrics, width, base) {
            lines.push(SlotLine {
                source: wrapped.source.start - block_start..wrapped.source.end - block_start,
                display: wrapped.display,
                content_source: wrapped.content_source.start - block_start
                    ..wrapped.content_source.end - block_start,
                content_display: wrapped.content_display,
                width: wrapped.width,
                height: line_height,
                baseline: ascent,
                y,
            });
            y += f64::from(line_height);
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
    let intersects_definition = definition_spans
        .iter()
        .any(|span| span.start < block_range.end && span.end > block_range.start);
    block.container_path().is_empty()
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
) -> BlockSlot {
    let block = &index.blocks()[position];
    let text = index.text_buffer().slice(block.range.clone());
    let map = block_map(cache, index, position, &text, definitions, reveal);
    let lines = slot_lines(
        &map,
        &text,
        metrics,
        width,
        metrics.line_height(),
        metrics.ascent(),
        ShapeStyle::from_block(block.leaf),
    );
    stats.lines_inserted += lines.len();
    let generation = *next_generation;
    *next_generation += 1;
    BlockSlot {
        id: block.id,
        content_hash: block.content_hash,
        reveal_key,
        definitions_stamp,
        leaf: block.leaf,
        containers: block.container_path().to_vec(),
        definition_overlap,
        source: source.clone(),
        char_range: block.range.clone(),
        text,
        map,
        atoms: AtomCache::default(),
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
fn block_map(
    cache: &mut InlineCache,
    index: &BlockIndex,
    position: usize,
    text: &str,
    definitions: &DefinitionMap,
    reveal: Reveal,
) -> DisplayMap {
    let block_range = index
        .block_byte_range(position)
        .expect("an indexed block has a byte range");
    let pieces = if has_no_block_claims(index, position, &block_range, definitions.spans()) {
        // The decoration of a block with no block-level claims is exactly its
        // inline decoration, so the retained definitions map can be used
        // without forcing `BlockIndex::definitions` to rebuild after an edit.
        let parse = cache.parse_tree_with(index, position, definitions);
        decorate(&parse, block_range.clone(), reveal.caret)
    } else {
        // Block-level claims (container prefixes, leaf markers, definition
        // spans) with the retained map: no `BlockIndex::definitions` rebuild
        // on the edit path.
        decorate_block_with_definitions(
            cache,
            index,
            position,
            reveal,
            definitions,
            definitions.spans(),
        )
    };
    let block_start = block_range.start;
    let shifted: Vec<DecorationPiece> = pieces
        .into_iter()
        .map(|piece| DecorationPiece {
            range: piece.range.start - block_start..piece.range.end - block_start,
            kind: piece.kind,
        })
        .collect();
    DisplayMap::from_pieces(text, 0..text.len(), &shifted, 0)
}

/// A read-only, lazily materialized view of a [`LayoutEngine`].
///
/// Every accessor returns absolute document geometry computed from the
/// block-relative slots: block source ranges come from the index range, block
/// display ranges and line ranges from prefix arrays, and a line's `y` from the
/// block prefix plus its local top. Nothing absolute is stored twice.
pub struct LayoutView<'a, M: TextMetrics> {
    engine: &'a LayoutEngine<M>,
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
        self.engine.slots.len()
    }

    /// Number of visual lines.
    pub fn line_count(&self) -> usize {
        self.engine.line_starts.last().copied().unwrap_or(0)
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
        0..self.engine.display_starts.last().copied().unwrap_or(0)
    }

    /// One visual line by flat index, in absolute document geometry.
    pub fn line(&self, line: usize) -> Option<LineBox> {
        let (block, local) = self.locate(line)?;
        let slot = &self.engine.slots[block];
        let slot_line = &slot.lines[local];
        let source_base = slot.source.start;
        let display_base = self.engine.display_starts[block];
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
            x: self.engine.inset,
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

    /// One block's absolute geometry.
    pub fn block(&self, block: usize) -> Option<BlockLayout> {
        let slot = self.engine.slots.get(block)?;
        let base = self.engine.heights.prefix(block);
        let mut height = 0.0f32;
        for local in 0..slot.lines.len() {
            let top = (base + slot.lines[local].y) as f32;
            let next = slot.lines.get(local + 1).map_or(slot.height, |line| line.y);
            height += (base + next) as f32 - top;
        }
        Some(BlockLayout {
            block,
            source: slot.source.clone(),
            display: self.engine.display_starts[block]..self.engine.display_starts[block + 1],
            lines: self.engine.line_starts[block]..self.engine.line_starts[block + 1],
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
        self.engine.slots.get(block).map(|slot| slot.source.clone())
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
        let slot = self.engine.slots.get(block)?;
        Some(BlockMap {
            map: &slot.map,
            source: slot.source.clone(),
            display: self.engine.display_starts[block]..self.engine.display_starts[block + 1],
        })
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
    pub fn line_stops(&self, line: usize) -> Option<crate::LineStops> {
        let (block, _) = self.locate(line)?;
        let slot = &self.engine.slots[block];
        let local_line = self.local_line(line)?;
        // A block whose map has no lines still has one synthetic line box.
        let atoms = match slot.map.line_of_source(local_line.source.start) {
            Some(display_line) => slot.atoms.atoms(
                &slot.map,
                &slot.text,
                display_line,
                &self.engine.metrics,
                ShapeStyle::from_block(slot.leaf),
            ),
            None => std::rc::Rc::new(Vec::new()),
        };
        Some(crate::LineStops::from_atoms(
            &atoms,
            &local_line,
            &self.engine.metrics,
            slot.source.start,
            self.engine.display_starts[block],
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
        let slot = &self.engine.slots[block];
        let local = source - slot.source.start;
        let position = slot
            .lines
            .iter()
            .rposition(|line| line.source.start <= local)?;
        Some(self.engine.line_starts[block] + position)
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
            .display_starts
            .partition_point(|&start| start <= display)
            .saturating_sub(1)
            .min(self.block_count() - 1);
        let base = self.engine.display_starts[block];
        let slot = &self.engine.slots[block];
        let local = slot
            .lines
            .partition_point(|line| base + line.display.start <= display)
            .saturating_sub(1);
        let mut index = self.engine.line_starts[block] + local;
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
        let slot = &self.engine.slots[block];
        Some(
            self.engine.display_starts[block]
                + slot
                    .map
                    .source_to_display(source - slot.source.start, Affinity::Before),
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
        let slot = &self.engine.slots[block];
        let local_source = source - slot.source.start;
        let display = slot.map.source_to_display(local_source, affinity);
        let display = slot.map.normalize_caret_position(display);
        let line_index = self.caret_line(block, local_source, affinity)?;
        let line = self.local_line(line_index)?;
        // Local line index: the slot cache is cleared on re-wrap, and the
        // stops are block-relative, so a moved slot still hits.
        let key = line_index - self.engine.line_starts[block];
        let stops = crate::hit::cached_stops(
            &slot.atoms,
            &slot.map,
            &slot.text,
            line.source.start,
            key,
            &line,
            &self.engine.metrics,
            ShapeStyle::from_block(slot.leaf),
        )?;
        let x = stops.x_at_with(display, affinity);
        Some(Rect::new(line.x + x, line.y, CARET_WIDTH, line.height))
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
        let slot = &self.engine.slots[line.block];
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
        let key = line_index - self.engine.line_starts[line.block];
        let stops = crate::hit::cached_stops(
            &slot.atoms,
            &slot.map,
            &slot.text,
            line.source.start,
            key,
            &line,
            &self.engine.metrics,
            ShapeStyle::from_block(slot.leaf),
        )?;
        let display = stops.nearest_display(x, affinity)?;
        let source = slot.map.display_to_source_with(display, affinity);
        Some(source.clamp(line.source.start, line.source.end) + slot.source.start)
    }

    /// Rebuild generation of block `block` (see
    /// [`LayoutEngine::block_generation`]).
    pub fn block_generation(&self, block: usize) -> Option<u64> {
        self.engine.block_generation(block)
    }

    /// Block containing `source`, with the offset clamped into it.
    fn block_for_source(&self, source: usize) -> Option<(usize, usize)> {
        if self.engine.slots.is_empty() {
            return None;
        }
        let index = self
            .engine
            .slots
            .partition_point(|slot| slot.source.start <= source)
            .saturating_sub(1)
            .min(self.engine.slots.len() - 1);
        let slot = &self.engine.slots[index];
        Some((index, source.clamp(slot.source.start, slot.source.end)))
    }

    /// Visual line owning `source` (block-relative) inside `block`.
    fn caret_line(&self, block: usize, source: usize, affinity: Affinity) -> Option<usize> {
        let position =
            crate::hit::caret_line_among(&self.engine.slots[block].lines, source, affinity)?;
        Some(self.engine.line_starts[block] + position)
    }

    /// One line with source and display ranges rebased to the block.
    fn local_line(&self, line: usize) -> Option<LineBox> {
        let (block, local) = self.locate(line)?;
        let slot = &self.engine.slots[block];
        let source_base = slot.source.start;
        let display_base = self.engine.display_starts[block];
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
        let block = self
            .engine
            .line_starts
            .partition_point(|&start| start <= line)
            .saturating_sub(1);
        Some((block, line - self.engine.line_starts[block]))
    }

    fn block_prefix(&self, block: usize) -> f64 {
        self.engine.heights.prefix(block)
    }

    fn line_top(&self, block: usize, local: usize) -> f32 {
        (self.block_prefix(block) + self.engine.slots[block].lines[local].y) as f32
    }

    fn line_end(&self, block: usize, local: usize) -> f32 {
        let slot = &self.engine.slots[block];
        let next = slot.lines.get(local + 1).map_or(slot.height, |line| line.y);
        (self.block_prefix(block) + next) as f32
    }

    /// Number of lines `k` with `f32(top(k)) <= y`: the largest such `k`.
    fn count_le(&self, y: f32) -> usize {
        let blocks = self.engine.slots.len();
        if blocks == 0 {
            return 0;
        }
        let block = self.engine.heights.prefix_le(y);
        if block >= blocks {
            return self.line_count();
        }
        let base = self.block_prefix(block);
        let mut last = 0;
        for (line, slot_line) in self.engine.slots[block].lines.iter().enumerate() {
            if ((base + slot_line.y) as f32) <= y {
                last = line;
            } else {
                break;
            }
        }
        self.engine.line_starts[block] + last
    }

    /// Number of lines `k` with `f32(top(k)) < y`: the largest such `k`.
    fn count_lt(&self, y: f32) -> usize {
        let blocks = self.engine.slots.len();
        if blocks == 0 {
            return 0;
        }
        let block = self.engine.heights.prefix_lt(y);
        if block >= blocks {
            return self.line_count();
        }
        let base = self.block_prefix(block);
        let mut last = 0;
        for (line, slot_line) in self.engine.slots[block].lines.iter().enumerate() {
            if ((base + slot_line.y) as f32) < y {
                last = line;
            } else {
                break;
            }
        }
        self.engine.line_starts[block] + last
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
