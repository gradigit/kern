//! The measured workloads: rope build, Markdown parse, inline span parse and
//! mixed edits on a rope vs a flat `String` vs a flat `Vec<char>`.
//!
//! One call to [`Workload::run_once`] executes every metric once. Warmup
//! passes are discarded; measured passes are the samples behind the
//! percentiles.
//!
//! Each sample is a batch mean: the operation is repeated until the batch has
//! run for at least [`MIN_BATCH`], and the sample is the total batch time
//! divided by the repetitions. A single 0.7 ms rope edit is otherwise mostly
//! timer and scheduler noise; the batch keeps the sample about the operation.
//! Buffer setup (e.g. building the rope) happens outside the timed region.

use std::hint::black_box;
use std::ops::Range;
use std::time::{Duration, Instant};

use kern_core::block_index::{BlockIndex, BlockKind};
use kern_core::count_events;
use kern_core::decorate_block;
use kern_core::decorate_block_cached;
use kern_core::parse_inline_tree_with;
use kern_core::parse_inlines_with;
use kern_core::rng::SplitMix64;
use kern_core::DefinitionMap;
use kern_core::DisplayMap;
use kern_core::InlineCache;
use kern_core::Reveal;
use ropey::Rope;

pub const EDITS: usize = 2000;
pub const EDIT_SEED: u64 = 0xB0FF_5EED;
/// Number of blocks in the stratified `inline_parse_ms` sample: the
/// "visible-ish" block count, spread across block families (see
/// [`inline_sample_blocks`]).
pub const INLINE_BLOCKS: usize = 200;

/// A small reference-link section measured together with the stratified
/// fixture sample.
///
/// The benchmark fixture contains no reference links, so without this section
/// `inline_parse_ms` would never exercise document-scoped definition
/// resolution (full, collapsed, shortcut and image references, a definition
/// inside a container, and a missing reference that must stay plain text).
///
/// This changes what `inline_parse_ms` measures compared to KU-win-005 (the
/// fixture sample plus this section); with no stored baseline its absolute
/// value is not comparable across units. The definition maps are built outside
/// the timed region - `inline_parse_ms` measures resolution, and the
/// O(document) map build is cached per revision by `BlockIndex::definitions`.
const REFERENCE_SECTION: &str = "\
[bench-ref]: https://example.com/bench \"Bench\"
[bench-img]: bench.png

See [the bench docs][bench-ref], [bench-ref][], [bench-ref] and
![bench logo][bench-img] plus a [missing][nowhere] reference.

> [quoted-ref]: /quoted
> quoted [bench-ref] and [quoted-ref] and ![logo][BENCH-IMG]

- listed [bench-ref]
";

/// Block families the inline sample is stratified across.
const INLINE_FAMILIES: usize = 7;

/// Family of a block for [`inline_sample_blocks`]: paragraph, heading, list,
/// quote, code, table, other.
///
/// The leaf decides code/table/heading first (a fence or table inside a list is
/// code/table), then the outermost container decides quote/list, then the
/// paragraph leaf. This keeps every family reachable in a real document.
fn inline_family(block: &kern_core::Block) -> usize {
    match block.leaf {
        BlockKind::FencedCode | BlockKind::IndentedCode => 4,
        BlockKind::Table => 5,
        BlockKind::AtxHeading(_) | BlockKind::SetextHeading(_) => 1,
        _ => match block.kind {
            BlockKind::BlockQuote => 3,
            BlockKind::UnorderedList | BlockKind::OrderedList | BlockKind::TaskList => 2,
            BlockKind::Paragraph => 0,
            _ => 6,
        },
    }
}

/// Block indices for the `inline_parse_ms` sample.
///
/// Exactly [`INLINE_BLOCKS`] indices (or every block of a smaller document),
/// stratified across [`INLINE_FAMILIES`]: slots are assigned round-robin to
/// non-empty families and each family's picks are evenly spaced through its
/// document order (first and last block at the extremes). The sample is
/// therefore not the first N blocks and always contains code, tables, lists
/// and quotes when the document has them.
fn inline_sample_blocks(index: &BlockIndex) -> Vec<usize> {
    let mut buckets: Vec<Vec<usize>> = vec![Vec::new(); INLINE_FAMILIES];
    for (i, block) in index.blocks().iter().enumerate() {
        buckets[inline_family(block)].push(i);
    }

    let target = INLINE_BLOCKS.min(index.blocks().len());
    let mut quotas = [0usize; INLINE_FAMILIES];
    let mut remaining = target;
    while remaining > 0 {
        let mut progressed = false;
        for family in 0..INLINE_FAMILIES {
            if remaining == 0 {
                break;
            }
            if quotas[family] < buckets[family].len() {
                quotas[family] += 1;
                remaining -= 1;
                progressed = true;
            }
        }
        if !progressed {
            break;
        }
    }

    let mut sample = Vec::with_capacity(target);
    for (family, bucket) in buckets.iter().enumerate() {
        let quota = quotas[family];
        for slot in 0..quota {
            // Evenly spaced, distinct while quota <= bucket.len().
            let pos = slot * bucket.len() / quota;
            sample.push(bucket[pos]);
        }
    }
    sample.sort_unstable();
    sample
}

/// `(block, reveal)` pairs for the decoration metrics: every sampled block
/// with two carets - none and a construct edge - so marker reveal is measured,
/// not just the no-caret state. Which two carets a block gets alternates by
/// **sample position**, not by the block's document index, so the choice is
/// not coupled to document structure.
fn decorate_sample(
    index: &BlockIndex,
    blocks: impl IntoIterator<Item = usize>,
) -> Vec<(usize, Reveal)> {
    let mut sample = Vec::new();
    for (position, block) in blocks.into_iter().enumerate() {
        let Some(range) = index.block_byte_range(block) else {
            continue;
        };
        let reveals = if position % 2 == 0 {
            [Reveal::NONE, Reveal::caret(range.start)]
        } else {
            [Reveal::caret(range.end), Reveal::NONE]
        };
        sample.extend(reveals.into_iter().map(|reveal| (block, reveal)));
    }
    sample
}

/// Default minimum time one sample spends executing its operation.
///
/// 200 ms is long enough that a single scheduler hiccup is diluted across
/// many repetitions of a fast operation (parse runs ~7 times per sample),
/// while staying negligible next to the multi-second flat-buffer metrics.
pub const MIN_BATCH: Duration = Duration::from_millis(200);

/// The effective batch budget: [`MIN_BATCH`], unless
/// `KERN_BENCH_MIN_BATCH_MS` overrides it.
///
/// Claim-grade runs use a longer window (e.g. 500 ms) so sub-millisecond
/// metrics clear the 10% CV variance gate on a quiet machine; development runs
/// keep the 200 ms default.
pub fn min_batch() -> Duration {
    batch_budget(std::env::var("KERN_BENCH_MIN_BATCH_MS").ok().as_deref())
}

/// Parse an optional batch-budget override; non-numeric or zero values keep
/// the default.
fn batch_budget(raw: Option<&str>) -> Duration {
    match raw.and_then(|value| value.trim().parse::<u64>().ok()) {
        Some(ms) if ms > 0 => Duration::from_millis(ms),
        _ => MIN_BATCH,
    }
}

/// Hard cap on repetitions in one batch. A zero-duration operation must error
/// out instead of looping forever.
pub const MAX_BATCH_REPETITIONS: u32 = 1_000_000;

/// One benchmark metric.
///
/// The metric tag travels with its measurement ([`Sample`]), so reordering
/// the workload can never mislabel a sample: there is no parallel array of
/// names and timings to keep in sync.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Metric {
    RopeBuild,
    Parse,
    InlineParse,
    InlineTreeParse,
    InlineCacheHit,
    DecorationUncached,
    DecorationCacheHit,
    DisplayMap,
    IncrementalReparse,
    EditRope,
    EditFlatString,
    EditFlatVecChar,
}

impl Metric {
    /// Every metric, in execution order.
    pub const ALL: [Metric; 12] = [
        Self::RopeBuild,
        Self::Parse,
        Self::InlineParse,
        Self::InlineTreeParse,
        Self::InlineCacheHit,
        Self::DecorationUncached,
        Self::DecorationCacheHit,
        Self::DisplayMap,
        Self::IncrementalReparse,
        Self::EditRope,
        Self::EditFlatString,
        Self::EditFlatVecChar,
    ];

    /// Stable report name (JSON key and table row).
    pub fn name(self) -> &'static str {
        match self {
            Self::RopeBuild => "rope_build_ms",
            Self::Parse => "parse_ms",
            Self::InlineParse => "inline_parse_ms",
            Self::InlineTreeParse => "inline_tree_parse_ms",
            Self::InlineCacheHit => "inline_cache_hit_ms",
            Self::DecorationUncached => "decoration_uncached_ms",
            Self::DecorationCacheHit => "decoration_cache_hit_ms",
            Self::DisplayMap => "display_map_ms",
            Self::IncrementalReparse => "incremental_reparse_ms",
            Self::EditRope => "edit_rope_ms",
            Self::EditFlatString => "edit_flat_string_incl_utf8_index_ms",
            Self::EditFlatVecChar => "edit_flat_vec_char_ms",
        }
    }
}

/// One measured sample: which metric, the batch-mean duration, and how many
/// operation repetitions were averaged into it.
#[derive(Debug, Clone, Copy)]
pub struct Sample {
    pub metric: Metric,
    pub duration: Duration,
    pub repetitions: u32,
}

/// One pre-generated edit, addressed by char offset so every buffer replays
/// exactly the same sequence.
#[derive(Debug, Clone)]
enum Edit {
    Insert { at: usize, text: String },
    Delete { at: usize, len: usize },
}

pub struct Workload {
    text: String,
    edits: Vec<Edit>,
    /// Base index for the incremental-reparse metric.
    reparse_index: BlockIndex,
    /// Document-scoped definitions of `reparse_index`, shared by every
    /// sampled inline parse.
    definitions: DefinitionMap,
    /// The single mid-document paragraph edit measured by
    /// `incremental_reparse_ms`.
    reparse_edit: (Range<usize>, &'static str),
    /// Stratified block indices measured by `inline_parse_ms`.
    inline_blocks: Vec<usize>,
    /// `(block, reveal)` pairs measured by the decoration metrics.
    decorate_blocks: Vec<(usize, Reveal)>,
    /// The fixed reference-link section and its definitions, measured
    /// together with the stratified sample.
    reference_index: BlockIndex,
    reference_definitions: DefinitionMap,
    /// `(block, reveal)` pairs of the reference section.
    reference_decorate_blocks: Vec<(usize, Reveal)>,
    pub doc_bytes: usize,
    pub doc_chars: usize,
    pub doc_lines: usize,
    pub parse_events: usize,
    /// Every buffer replayed the edit sequence to identical text.
    pub equivalence: bool,
}

impl Workload {
    pub fn new(text: String, edit_count: usize, seed: u64) -> Self {
        let doc_bytes = text.len();
        let doc_chars = text.chars().count();
        let doc_lines = text.matches('\n').count() + 1;
        let parse_events = count_events(&text);
        let edits = generate_edits(doc_chars, edit_count, seed);
        let equivalence = check_equivalence(&text, &edits);
        let reparse_index = BlockIndex::new(&text);
        let definitions = DefinitionMap::from_index(&reparse_index);
        let reparse_edit = mid_document_paragraph_edit(&reparse_index);
        let inline_blocks = inline_sample_blocks(&reparse_index);
        let decorate_blocks = decorate_sample(&reparse_index, inline_blocks.iter().copied());
        let reference_index = BlockIndex::new(REFERENCE_SECTION);
        let reference_definitions = DefinitionMap::from_index(&reference_index);
        let reference_decorate_blocks =
            decorate_sample(&reference_index, 0..reference_index.blocks().len());
        Self {
            text,
            edits,
            reparse_index,
            definitions,
            reparse_edit,
            inline_blocks,
            decorate_blocks,
            reference_index,
            reference_definitions,
            reference_decorate_blocks,
            doc_bytes,
            doc_chars,
            doc_lines,
            parse_events,
            equivalence,
        }
    }

    /// One pass over every metric, in [`Metric::ALL`] order.
    pub fn run_once(&self) -> Result<Vec<Sample>, String> {
        let text = &self.text;
        let edits = &self.edits;
        let mut samples = Vec::with_capacity(Metric::ALL.len());

        let (duration, repetitions) = timed_batch(|| {
            let started = Instant::now();
            let rope = Rope::from_str(black_box(text));
            black_box(&rope);
            started.elapsed()
        })?;
        samples.push(Sample {
            metric: Metric::RopeBuild,
            duration,
            repetitions,
        });

        let (duration, repetitions) = timed_batch(|| {
            let started = Instant::now();
            let events = count_events(black_box(text));
            black_box(events);
            started.elapsed()
        })?;
        samples.push(Sample {
            metric: Metric::Parse,
            duration,
            repetitions,
        });

        // Inline spans for the stratified sample of INLINE_BLOCKS blocks plus
        // the fixed reference-link section: the per-block work a renderer does
        // for visible-ish content, including document-scoped reference
        // resolution. The indexes and definition maps are built outside the
        // timer; only the per-block inline parse is measured.
        let inline_blocks = &self.inline_blocks;
        let definitions = &self.definitions;
        let reference_index = &self.reference_index;
        let reference_definitions = &self.reference_definitions;
        let (duration, repetitions) = timed_batch(|| {
            let started = Instant::now();
            let mut span_count = 0usize;
            for &block_index in inline_blocks {
                span_count +=
                    parse_inlines_with(&self.reparse_index, block_index, definitions).len();
            }
            for block_index in 0..reference_index.blocks().len() {
                span_count +=
                    parse_inlines_with(reference_index, block_index, reference_definitions).len();
            }
            black_box(span_count);
            started.elapsed()
        })?;
        samples.push(Sample {
            metric: Metric::InlineParse,
            duration,
            repetitions,
        });

        // The same sweep with the tree fold: `InlineCache::parse` runs this on
        // a cold miss now that entries hold the full `InlineParse`, so the
        // ratio to `inline_parse_ms` is the cold-`parse` regression.
        let (duration, repetitions) = timed_batch(|| {
            let started = Instant::now();
            let mut node_count = 0usize;
            for &block_index in inline_blocks {
                node_count += parse_inline_tree_with(&self.reparse_index, block_index, definitions)
                    .nodes
                    .len();
            }
            for block_index in 0..reference_index.blocks().len() {
                node_count +=
                    parse_inline_tree_with(reference_index, block_index, reference_definitions)
                        .nodes
                        .len();
            }
            black_box(node_count);
            started.elapsed()
        })?;
        samples.push(Sample {
            metric: Metric::InlineTreeParse,
            duration,
            repetitions,
        });

        // The same sweep through a warmed `InlineCache`: every lookup in the
        // timed region must be a hit, so this is the re-render cost.
        //
        // Population (parsing every sampled block into the cache) happens
        // inside the repetition but outside the timer: each repetition pays
        // the full cold parse cost in wall time, while the sample measures
        // only the hit path. The cache is sized to exactly the number of
        // entries populated, and the misses recorded during the timed sweep
        // are checked afterwards so a capacity or key regression cannot turn
        // this metric into a mixed hit/miss number.
        let mut timed_sweep_misses = 0u64;
        let (duration, repetitions) = timed_batch(|| {
            let mut cache =
                InlineCache::with_capacity(inline_blocks.len() + reference_index.blocks().len());
            for &block_index in inline_blocks {
                cache.parse(&self.reparse_index, block_index);
            }
            for block_index in 0..reference_index.blocks().len() {
                cache.parse(reference_index, block_index);
            }
            let misses_before = cache.misses();
            let started = Instant::now();
            let mut span_count = 0usize;
            for &block_index in inline_blocks {
                span_count += cache.parse(&self.reparse_index, block_index).len();
            }
            for block_index in 0..reference_index.blocks().len() {
                span_count += cache.parse(reference_index, block_index).len();
            }
            black_box(span_count);
            let elapsed = started.elapsed();
            timed_sweep_misses += cache.misses() - misses_before;
            elapsed
        })?;
        if timed_sweep_misses != 0 {
            return Err(format!(
                "inline_cache_hit_ms recorded {timed_sweep_misses} cache misses in its timed \
                 sweep; the metric must measure hits only"
            ));
        }
        samples.push(Sample {
            metric: Metric::InlineCacheHit,
            duration,
            repetitions,
        });

        // Full per-block decoration, uncached: inline parse + block marker
        // claims + overlay for the same sampled blocks and reveals the cached
        // sweep uses below. This is the baseline the cache is measured against.
        let decorate_blocks = &self.decorate_blocks;
        let reference_decorate_blocks = &self.reference_decorate_blocks;
        let (duration, repetitions) = timed_batch(|| {
            let started = Instant::now();
            let mut piece_count = 0usize;
            for &(block_index, reveal) in decorate_blocks {
                piece_count += decorate_block(&self.reparse_index, block_index, reveal).len();
            }
            for &(block_index, reveal) in reference_decorate_blocks {
                piece_count += decorate_block(reference_index, block_index, reveal).len();
            }
            black_box(piece_count);
            started.elapsed()
        })?;
        samples.push(Sample {
            metric: Metric::DecorationUncached,
            duration,
            repetitions,
        });

        // The same decoration sweep through a warmed `InlineCache`: the inline
        // parse (the expensive part) comes from the cache, so only the
        // decoration walk and the block claims remain. Population happens
        // inside the repetition but outside the timer, and the timed sweep
        // must record zero misses.
        let mut timed_decoration_misses = 0u64;
        let (duration, repetitions) = timed_batch(|| {
            let mut cache =
                InlineCache::with_capacity(decorate_blocks.len() + reference_decorate_blocks.len());
            for &(block_index, _) in decorate_blocks {
                cache.parse_tree(&self.reparse_index, block_index);
            }
            for &(block_index, _) in reference_decorate_blocks {
                cache.parse_tree(reference_index, block_index);
            }
            let misses_before = cache.misses();
            let started = Instant::now();
            let mut piece_count = 0usize;
            for &(block_index, reveal) in decorate_blocks {
                piece_count +=
                    decorate_block_cached(&mut cache, &self.reparse_index, block_index, reveal)
                        .len();
            }
            for &(block_index, reveal) in reference_decorate_blocks {
                piece_count +=
                    decorate_block_cached(&mut cache, reference_index, block_index, reveal).len();
            }
            black_box(piece_count);
            let elapsed = started.elapsed();
            timed_decoration_misses += cache.misses() - misses_before;
            elapsed
        })?;
        if timed_decoration_misses != 0 {
            return Err(format!(
                "decoration_cache_hit_ms recorded {timed_decoration_misses} cache misses in its \
                 timed sweep; the metric must measure hits only"
            ));
        }
        samples.push(Sample {
            metric: Metric::DecorationCacheHit,
            duration,
            repetitions,
        });

        // Display maps over the same sampled blocks and reveals, through a
        // warmed `InlineCache` (the KU-win-011 cached-decoration path). The
        // cache is populated inside the repetition but outside the timer, and
        // the timed sweep must record zero misses; the measured part is the
        // cached decoration walk plus the display build (entry walk, line table
        // and the two coordinate spaces).
        let display_sample: Vec<(&BlockIndex, usize, Reveal)> = decorate_blocks
            .iter()
            .map(|&(block_index, reveal)| (&self.reparse_index, block_index, reveal))
            .chain(
                reference_decorate_blocks
                    .iter()
                    .map(|&(block_index, reveal)| (reference_index, block_index, reveal)),
            )
            .collect();
        let mut timed_display_misses = 0u64;
        let (duration, repetitions) = timed_batch(|| {
            let mut cache = InlineCache::with_capacity(display_sample.len());
            for &(index, block_index, _) in &display_sample {
                cache.parse_tree(index, block_index);
            }
            let misses_before = cache.misses();
            let started = Instant::now();
            let mut display_units = 0usize;
            let mut base = 0usize;
            for &(index, block_index, reveal) in &display_sample {
                let map = DisplayMap::build_cached(&mut cache, index, block_index, reveal, base);
                display_units += map.display_len();
                base = map.display().end;
            }
            black_box(display_units);
            let elapsed = started.elapsed();
            timed_display_misses += cache.misses() - misses_before;
            elapsed
        })?;
        if timed_display_misses != 0 {
            return Err(format!(
                "display_map_ms recorded {timed_display_misses} cache misses in its timed \
                 sweep; the metric must measure the cached path"
            ));
        }
        samples.push(Sample {
            metric: Metric::DisplayMap,
            duration,
            repetitions,
        });

        // One paragraph edit through the incremental block index: the
        // paragraph nearest the document midpoint. The base index is cloned
        // outside the timed region, so the sample is just the edit +
        // dirty-region reparse + splice.
        //
        // This is the well-behaved case: a top-level paragraph at a blank-line
        // boundary. An edit in a document without safe boundaries (one long
        // list, no blank lines) degenerates to a full rebuild (~1x), so the
        // ratio against `parse_ms` is fixture-specific, not a general claim.
        let (duration, repetitions) = timed_batch(|| {
            let mut index = self.reparse_index.clone();
            let started = Instant::now();
            index.apply_edit(self.reparse_edit.0.clone(), self.reparse_edit.1);
            black_box(&index);
            started.elapsed()
        })?;
        samples.push(Sample {
            metric: Metric::IncrementalReparse,
            duration,
            repetitions,
        });

        let (duration, repetitions) = timed_batch(|| {
            let mut rope = Rope::from_str(text);
            let started = Instant::now();
            apply_rope(&mut rope, edits);
            black_box(&rope);
            started.elapsed()
        })?;
        samples.push(Sample {
            metric: Metric::EditRope,
            duration,
            repetitions,
        });

        // Includes the UTF-8 char->byte boundary scan a flat String must do.
        let (duration, repetitions) = timed_batch(|| {
            let mut flat = text.clone();
            let started = Instant::now();
            apply_string(&mut flat, edits);
            black_box(&flat);
            started.elapsed()
        })?;
        samples.push(Sample {
            metric: Metric::EditFlatString,
            duration,
            repetitions,
        });

        // Structural comparison: O(1) indexing + O(n) memmove, no UTF-8 scan.
        let (duration, repetitions) = timed_batch(|| {
            let mut flat: Vec<char> = text.chars().collect();
            let started = Instant::now();
            apply_vec_char(&mut flat, edits);
            black_box(&flat);
            started.elapsed()
        })?;
        samples.push(Sample {
            metric: Metric::EditFlatVecChar,
            duration,
            repetitions,
        });

        Ok(samples)
    }
}

/// Repeat `op` until at least [`MIN_BATCH`] of measured time has accumulated
/// and return the mean measured duration per repetition plus the repetition
/// count.
///
/// Errors instead of looping forever if `op` reports zero time for
/// [`MAX_BATCH_REPETITIONS`] repetitions (e.g. a measurement that got
/// optimized away).
fn timed_batch(mut op: impl FnMut() -> Duration) -> Result<(Duration, u32), String> {
    let budget = min_batch();
    let mut total = Duration::ZERO;
    let mut repetitions = 0u32;
    loop {
        total += op();
        repetitions += 1;
        if total >= budget {
            return Ok((total / repetitions, repetitions));
        }
        if repetitions >= MAX_BATCH_REPETITIONS {
            return Err(format!(
                "operation did not accumulate {budget:?} after {MAX_BATCH_REPETITIONS} \
                 repetitions (zero-duration measurement?)"
            ));
        }
    }
}

/// Pick the single edit measured by `incremental_reparse_ms`: a one-character
/// insertion in the middle of the paragraph block nearest the document
/// midpoint (offset 0 when the document has no paragraph).
fn mid_document_paragraph_edit(index: &BlockIndex) -> (Range<usize>, &'static str) {
    let mid = index.text_buffer().len_chars() / 2;
    let distance = |block: &&kern_core::Block| {
        if block.range.start > mid {
            block.range.start - mid
        } else {
            mid.saturating_sub(block.range.end)
        }
    };
    let paragraph = index
        .blocks()
        .iter()
        .filter(|block| block.kind == BlockKind::Paragraph)
        .min_by_key(distance);
    match paragraph {
        Some(block) => {
            let at = block.range.start + (block.range.end - block.range.start) / 2;
            (at..at, "x")
        }
        None => (0..0, "x"),
    }
}

/// Generate `count` mixed insert/delete edits against a shadow document length
/// so every edit is in range for the real document too.
fn generate_edits(initial_len: usize, count: usize, seed: u64) -> Vec<Edit> {
    let mut rng = SplitMix64::new(seed);
    let mut shadow_len = initial_len;
    let mut edits = Vec::with_capacity(count);

    for _ in 0..count {
        let do_insert = shadow_len == 0 || rng.below(100) < 50;
        if do_insert {
            let at = rng.below(shadow_len + 1);
            let text_len = 1 + rng.below(8);
            let text: String = (0..text_len)
                .map(|_| {
                    if rng.below(10) == 0 {
                        ['é', '中', '🙂'][rng.below(3)]
                    } else {
                        ['a', 'b', 'c', 'x', ' ', '\n'][rng.below(6)]
                    }
                })
                .collect();
            shadow_len += text.chars().count();
            edits.push(Edit::Insert { at, text });
        } else {
            let at = rng.below(shadow_len);
            let len = 1 + rng.below((shadow_len - at).min(8));
            shadow_len -= len;
            edits.push(Edit::Delete { at, len });
        }
    }
    edits
}

fn apply_rope(rope: &mut Rope, edits: &[Edit]) {
    for edit in edits {
        match edit {
            Edit::Insert { at, text } => rope.insert(*at, text),
            Edit::Delete { at, len } => {
                rope.remove(*at..*at + *len);
            }
        }
    }
}

fn char_to_byte(text: &str, char_idx: usize) -> usize {
    text.char_indices()
        .nth(char_idx)
        .map(|(byte, _)| byte)
        .unwrap_or(text.len())
}

/// Flat `String` edits. Each op pays a linear UTF-8 char->byte boundary scan
/// on top of the O(n) memmove - that cost is part of this buffer's design.
fn apply_string(text: &mut String, edits: &[Edit]) {
    for edit in edits {
        match edit {
            Edit::Insert { at, text: inserted } => {
                let byte = char_to_byte(text, *at);
                text.insert_str(byte, inserted);
            }
            Edit::Delete { at, len } => {
                let start = char_to_byte(text, *at);
                let end = char_to_byte(text, *at + *len);
                text.replace_range(start..end, "");
            }
        }
    }
}

/// Flat `Vec<char>` edits: O(1) indexing, O(n) memmove. This isolates the
/// structural cost of a contiguous buffer without the UTF-8 boundary scan.
fn apply_vec_char(chars: &mut Vec<char>, edits: &[Edit]) {
    for edit in edits {
        match edit {
            Edit::Insert { at, text } => {
                let at = (*at).min(chars.len());
                chars.splice(at..at, text.chars());
            }
            Edit::Delete { at, len } => {
                let start = (*at).min(chars.len());
                let end = (*at + *len).min(chars.len()).max(start);
                chars.drain(start..end);
            }
        }
    }
}

/// Prove every buffer replays the identical edit sequence to the same text.
fn check_equivalence(text: &str, edits: &[Edit]) -> bool {
    let mut rope = Rope::from_str(text);
    apply_rope(&mut rope, edits);
    let mut flat_string = text.to_string();
    apply_string(&mut flat_string, edits);
    let mut flat_chars: Vec<char> = text.chars().collect();
    apply_vec_char(&mut flat_chars, edits);
    let rope_text = rope.to_string();
    rope_text == flat_string
        && rope_text.chars().eq(flat_chars.iter().copied())
        && rope.len_chars() == flat_chars.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workload_reports_consistent_document_shape() {
        let text = "# Title\n\nSome *markdown* text.\n".to_string();
        let workload = Workload::new(text.clone(), 50, EDIT_SEED);
        assert_eq!(workload.doc_bytes, text.len());
        assert_eq!(workload.doc_chars, text.chars().count());
        assert_eq!(workload.doc_lines, text.matches('\n').count() + 1);
        assert_eq!(workload.parse_events, count_events(&text));
        assert!(workload.equivalence, "buffers must replay identically");
    }

    #[test]
    fn batch_budget_parses_overrides() {
        assert_eq!(batch_budget(None), MIN_BATCH);
        assert_eq!(batch_budget(Some("500")), Duration::from_millis(500));
        assert_eq!(batch_budget(Some(" 250 ")), Duration::from_millis(250));
        assert_eq!(batch_budget(Some("0")), MIN_BATCH);
        assert_eq!(batch_budget(Some("nope")), MIN_BATCH);
        assert_eq!(batch_budget(Some("-5")), MIN_BATCH);
    }

    #[test]
    fn metric_names_are_unique_and_cover_every_metric() {
        let names: Vec<&str> = Metric::ALL.iter().map(|metric| metric.name()).collect();
        // The literal set is part of the harness contract: assert it directly
        // so a metric accidentally dropped from `Metric::ALL` is caught.
        assert_eq!(
            names,
            vec![
                "rope_build_ms",
                "parse_ms",
                "inline_parse_ms",
                "inline_tree_parse_ms",
                "inline_cache_hit_ms",
                "decoration_uncached_ms",
                "decoration_cache_hit_ms",
                "display_map_ms",
                "incremental_reparse_ms",
                "edit_rope_ms",
                "edit_flat_string_incl_utf8_index_ms",
                "edit_flat_vec_char_ms",
            ]
        );
    }

    #[test]
    fn inline_sample_is_stratified_across_block_families() {
        let text = "# h\n\npara\n\n- item\n\n> quote\n\n```\ncode\n```\n\n| a |\n|---|\n| 1 |\n";
        let index = BlockIndex::new(text);
        let sample = inline_sample_blocks(&index);
        // Small document: every block is sampled.
        assert_eq!(sample.len(), index.blocks().len());
        let families: std::collections::BTreeSet<usize> = sample
            .iter()
            .map(|&i| inline_family(&index.blocks()[i]))
            .collect();
        // paragraph, heading, list, quote, code, table
        for family in [0usize, 1, 2, 3, 4, 5] {
            assert!(
                families.contains(&family),
                "family {family} missing from {families:?}"
            );
        }
        // Sorted and unique.
        assert!(sample.windows(2).all(|pair| pair[0] < pair[1]));
    }

    #[test]
    fn inline_sample_keeps_its_count_fixed() {
        let text = format!(
            "{}{}",
            "para *em*\n\n".repeat(300),
            "# heading\n\n```\ncode\n```\n\n| a |\n|---|\n| 1 |\n"
        );
        let index = BlockIndex::new(&text);
        assert!(index.blocks().len() > INLINE_BLOCKS);
        let sample = inline_sample_blocks(&index);
        assert_eq!(sample.len(), INLINE_BLOCKS);
        // Not the first N blocks: the sample reaches the end of the document.
        assert!(sample.last().is_some_and(|&last| last > INLINE_BLOCKS));
    }

    #[test]
    fn reference_section_exercises_reference_resolution() {
        let index = BlockIndex::new(REFERENCE_SECTION);
        let definitions = DefinitionMap::from_index(&index);
        assert_eq!(definitions.len(), 3, "{definitions:?}");
        assert!(definitions.get("bench-ref").is_some());
        assert!(definitions.get("BENCH-IMG").is_some());
        // The quoted definition is document-scoped from inside its container.
        assert!(definitions.get("quoted-ref").is_some());
        assert_eq!(
            definitions.get("quoted-ref").unwrap().destination,
            "/quoted"
        );

        let spans: Vec<kern_core::InlineSpan> = (0..index.blocks().len())
            .flat_map(|block| parse_inlines_with(&index, block, &definitions))
            .collect();
        let links = spans
            .iter()
            .filter(|span| span.kind == kern_core::InlineKind::Link)
            .count();
        let images = spans
            .iter()
            .filter(|span| span.kind == kern_core::InlineKind::Image)
            .count();
        assert_eq!(links, 6, "{spans:?}");
        assert_eq!(images, 2, "{spans:?}");

        // The undefined reference stays plain text: no span touches it.
        let missing = REFERENCE_SECTION
            .find("[missing][nowhere]")
            .expect("in section");
        let missing = missing..missing + "[missing][nowhere]".len();
        assert!(
            spans
                .iter()
                .all(|span| span.range.end <= missing.start || missing.end <= span.range.start),
            "{spans:?}"
        );
    }

    #[test]
    fn run_once_returns_one_sample_per_metric_in_order() {
        let workload = Workload::new("hello world\n".to_string(), 10, EDIT_SEED);
        let samples = workload.run_once().expect("measurable");
        assert_eq!(samples.len(), Metric::ALL.len());
        for (sample, expected) in samples.iter().zip(Metric::ALL) {
            assert_eq!(sample.metric, expected);
            assert!(!sample.duration.is_zero());
            assert!(sample.repetitions >= 1);
        }
    }

    #[test]
    fn inline_cache_hit_sweep_records_no_misses() {
        // `run_once` errors when the timed cache sweep records a miss, so this
        // pins that the metric really measures the hit path.
        let workload = Workload::new(
            "hello *world*\n\nsecond `code`\n".to_string(),
            10,
            EDIT_SEED,
        );
        workload
            .run_once()
            .expect("the inline cache hit sweep must not miss");
    }

    #[test]
    fn decoration_cache_hit_sweep_records_no_misses() {
        // Same contract for the decoration metric: the warmed sweep must only
        // hit, and both decoration metrics must measure the same blocks.
        let workload = Workload::new(
            "hello *world*\n\nsecond `code`\n\n> quote **strong**\n".to_string(),
            10,
            EDIT_SEED,
        );
        assert_eq!(
            workload.decorate_blocks.len(),
            workload.inline_blocks.len() * 2,
            "decoration samples two carets per block of the span sweep"
        );
        workload
            .run_once()
            .expect("the decoration cache hit sweep must not miss");
    }

    #[test]
    fn incremental_reparse_edit_matches_a_full_parse() {
        let text =
            "# Title\n\nfirst paragraph with some words\n\nsecond paragraph\n\n```\ncode\n```\n";
        let workload = Workload::new(text.to_string(), 10, EDIT_SEED);
        let (range, replacement) = workload.reparse_edit.clone();
        let mut index = workload.reparse_index.clone();
        index.apply_edit(range, replacement);
        let incremental: Vec<(BlockKind, std::ops::Range<usize>)> = index
            .blocks()
            .iter()
            .map(|block| (block.kind, block.range.clone()))
            .collect();
        let full: Vec<(BlockKind, std::ops::Range<usize>)> = index
            .full_parse()
            .iter()
            .map(|block| (block.kind, block.range.clone()))
            .collect();
        assert_eq!(incremental, full);
    }

    #[test]
    fn timed_batch_accumulates_to_the_budget_and_returns_the_mean() {
        let mut calls = 0;
        let (mean, repetitions) = timed_batch(|| {
            calls += 1;
            Duration::from_millis(10)
        })
        .expect("measurable");
        assert_eq!(mean, Duration::from_millis(10));
        assert_eq!(repetitions, calls);
        assert!(
            calls >= (MIN_BATCH.as_millis() / 10) as u32,
            "batch must keep running until the budget is spent, got {calls} calls"
        );
    }

    #[test]
    fn timed_batch_errors_instead_of_looping_forever() {
        assert!(timed_batch(|| Duration::ZERO).is_err());
    }
}
