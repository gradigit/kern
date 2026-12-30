//! Bounded cache of inline parses.
//!
//! Parsing every block's inlines on every render is wasteful: a block's parse
//! only changes when its content, its position, the document's reference
//! definitions, or the parser itself change. [`InlineCache`] keys entries by
//! exactly those inputs and reuses the result otherwise, with hit/miss
//! accounting for the benchmark and tests.
//!
//! Each entry stores the full [`InlineParse`] - tree, links and spans. The
//! shared span slice is materialized lazily on the first [`InlineCache::parse`]
//! call, so [`InlineCache::parse_tree`] (the layout path) never pays for a
//! duplicate slice and [`InlineCache::parse`] keeps serving the pre-tree span
//! API without re-parsing or re-deriving it.

use std::collections::HashMap;
use std::sync::Arc;

use crate::block_index::{Block, BlockIndex, BlockKind};
use crate::decoration::DecorationScratch;
use crate::inline::{parse_inline_tree_in_block_with_scratch, Frame, InlineParse, InlineSpan};

/// Version of the inline parse algorithm.
///
/// Bump this whenever span or tree output changes for the same input, so
/// cached entries from an older parser can never be reused.
pub const INLINE_PARSER_VERSION: u16 = 5;

/// Everything a cached inline parse depends on.
///
/// `start_byte` is the block's start as a UTF-8 **byte** offset, the same
/// coordinate system as the cached ranges. The byte start depends on the byte
/// lengths of every earlier block, so keying on the char start would serve
/// stale ranges after an edit that keeps the char count but changes the byte
/// length (`a` -> `Σ`).
///
/// `definitions` is [`DefinitionMap::identity`](crate::DefinitionMap::identity),
/// not the fingerprint: the cached tree embeds every reference's
/// [`Definition::epoch`](crate::Definition), which changes on attribution-only
/// edits (unshadowing an identical duplicate, trailing whitespace) that leave
/// the resolved destination and title - and therefore the fingerprint - the
/// same.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct CacheKey {
    block_id: u64,
    content_hash: u64,
    start_byte: usize,
    definitions: u64,
    parser: u16,
    leaf: BlockKind,
    interactive: bool,
}

/// A bounded cache of per-block inline parses.
///
/// Entries are keyed by the block's identity and content hash, its start
/// **byte** offset (tree and span ranges are absolute document byte offsets),
/// the document's definition identity, and [`INLINE_PARSER_VERSION`]. A
/// changed block, a moved block, a changed reference definition, or a parser
/// version bump all miss; nothing else does.
///
/// # Length-changing edits
///
/// An edit that changes the document's length shifts the start offset of every
/// later block, so those blocks miss even when their content is unchanged.
/// That is conservative and always correct - the cached ranges are absolute
/// and would otherwise be stale - but it means the hit rate after such an edit
/// is limited to the untouched prefix. Storing ranges block-relative and
/// rebasing them on hit would recover the suffix; until then the suffix miss is
/// the documented behavior.
///
/// # Sharing and lifetimes
///
/// `InlineCache` is `Send + Sync` (it holds a `HashMap<CacheKey, CacheEntry>`
/// and counters), but every operation takes `&mut self`, so one owner uses it
/// at a time and concurrent use needs external locking. Returned trees and
/// spans are immutable `Arc`s and stay valid after the cache clears or evicts
/// their entry: `max_entries` bounds cached entries, not live parses or their
/// bytes.
///
/// When the cache is full it is cleared rather than evicted one by one -
/// simple, predictable, and cheap enough until measurements justify LRU.
#[derive(Debug)]
pub struct InlineCache {
    entries: HashMap<CacheKey, CacheEntry>,
    max_entries: usize,
    hits: u64,
    misses: u64,
    /// Reusable fold buffer: parsing one block at a time, so the frame arena
    /// is cleared between blocks and its allocation kept for the next block.
    frames: Vec<Frame>,
    /// Reusable decoration buffers (line table, claims, inline pieces,
    /// disjoint-sweep scratch), cleared at the start of every block.
    decoration: DecorationScratch,
}

/// One cached block parse: the full tree and its span view.
///
/// [`InlineParse::spans`] is duplicated as an `Arc<[InlineSpan]>` so the
/// pre-tree [`InlineCache::parse`] API can keep returning a shared slice
/// without cloning on every hit.
#[derive(Debug)]
struct CacheEntry {
    tree: Arc<InlineParse>,
    /// Shared span view, materialized on the first `parse` call. Tree-only
    /// callers (layout decoration) never need the duplicate slice, so it is
    /// not allocated for them.
    spans: Option<Arc<[InlineSpan]>>,
}

/// Cache key for block `block` starting at document byte `start_byte`.
fn cache_key(
    index: &BlockIndex,
    block: &Block,
    start_byte: usize,
    definitions: &crate::DefinitionMap,
) -> CacheKey {
    CacheKey {
        block_id: block.id,
        content_hash: block.content_hash,
        // Byte offsets, so the key's start must be one too: a
        // same-char-count edit can still move every later byte start.
        start_byte,
        // Attribution-aware: the cached tree embeds definition epochs.
        definitions: definitions.identity(),
        parser: INLINE_PARSER_VERSION,
        leaf: block.leaf,
        interactive: index.interactive_syntax(),
    }
}

/// Parse `block`'s inline tree from its extracted `source` (miss path).
pub(crate) fn parse_block_tree(
    index: &BlockIndex,
    position: usize,
    source: &str,
    start_byte: usize,
    definitions: &crate::DefinitionMap,
    frames: &mut Vec<Frame>,
) -> InlineParse {
    // Code blocks and thematic breaks have no inline Markdown: pulldown
    // only emits their text or rule event, never an inline construct.
    // (HtmlBlock is deliberately not skipped: the scanner's type-7
    // "complete tag alone" rule also accepts lines like `<a@b.c>` that
    // pulldown parses as an email autolink, so its inline parse can
    // still produce a link.)
    match index.blocks()[position].leaf {
        BlockKind::TextPage => index.page_tree(position, definitions),
        BlockKind::Table if index.interactive_syntax() => {
            crate::inline::parse_table_tree(source, start_byte, definitions, frames)
        }
        BlockKind::CodePage
        | BlockKind::SourceLine
        | BlockKind::FencedCode
        | BlockKind::IndentedCode
        | BlockKind::ThematicBreak => InlineParse::default(),
        _ => parse_inline_tree_in_block_with_scratch(source, start_byte, definitions, frames),
    }
}

impl Default for InlineCache {
    fn default() -> Self {
        Self::with_capacity(4096)
    }
}

impl InlineCache {
    /// A cache holding at most `max_entries` block parses (minimum 1).
    pub fn with_capacity(max_entries: usize) -> Self {
        Self {
            entries: HashMap::new(),
            max_entries: max_entries.max(1),
            hits: 0,
            misses: 0,
            frames: Vec::new(),
            decoration: DecorationScratch::default(),
        }
    }

    /// Reusable per-block decoration buffers (see [`DecorationScratch`]).
    pub(crate) fn decoration_scratch(&mut self) -> &mut DecorationScratch {
        &mut self.decoration
    }

    /// Inline spans of block `block_index`, from the cache when possible.
    ///
    /// Returns an empty list when the index has no such block. This is the
    /// span view of [`parse_tree`](Self::parse_tree): the same cached entry
    /// backs both, and the result is byte-identical to
    /// [`parse_inlines`](crate::parse_inlines).
    pub fn parse(&mut self, index: &BlockIndex, block_index: usize) -> Arc<[InlineSpan]> {
        let Some(block) = index.blocks().get(block_index) else {
            return Arc::from(Vec::new());
        };
        let start_byte = index.text_buffer().char_to_byte(block.range.start);
        let key = cache_key(index, block, start_byte, index.definitions());
        if let Some(entry) = self.entries.get(&key) {
            self.hits += 1;
            if let Some(spans) = &entry.spans {
                return Arc::clone(spans);
            }
            // Materialized once; later hits take the branch above.
            let spans: Arc<[InlineSpan]> = Arc::from(entry.tree.spans.as_slice());
            self.entries
                .get_mut(&key)
                .expect("entry was just found")
                .spans = Some(Arc::clone(&spans));
            return spans;
        }
        self.misses += 1;
        let source = index.text_buffer().slice(block.range.clone());
        let tree = Arc::new(parse_block_tree(
            index,
            block_index,
            &source,
            start_byte,
            index.definitions(),
            &mut self.frames,
        ));
        let spans: Arc<[InlineSpan]> = Arc::from(tree.spans.as_slice());
        self.insert_entry(key, tree, Some(Arc::clone(&spans)));
        spans
    }

    /// Full inline parse of block `block_index`, from the cache when possible.
    ///
    /// Returns an empty parse when the index has no such block. A hit returns
    /// the identical `Arc` (the same allocation), not a copy.
    pub fn parse_tree(&mut self, index: &BlockIndex, block_index: usize) -> Arc<InlineParse> {
        self.parse_tree_with(index, block_index, index.definitions())
    }

    /// [`parse_tree`](Self::parse_tree) resolving references against
    /// `definitions` instead of [`BlockIndex::definitions`].
    ///
    /// `definitions` must describe the same document as `index` (same labels,
    /// spans in the index's current byte coordinates): a caller that retains a
    /// map across edits rebases it first
    /// ([`DefinitionMap::rebase`](crate::DefinitionMap::rebase)). The cache key
    /// is the passed map's [`identity`](crate::DefinitionMap::identity), so
    /// mixing this with [`parse_tree`](Self::parse_tree) on one block can
    /// never false-hit: the keys differ whenever the maps do.
    pub fn parse_tree_with(
        &mut self,
        index: &BlockIndex,
        block_index: usize,
        definitions: &crate::DefinitionMap,
    ) -> Arc<InlineParse> {
        match self.entry_tree(index, block_index, definitions, None, None) {
            Some(tree) => tree,
            None => Arc::new(InlineParse::default()),
        }
    }

    /// [`parse_tree_with`](Self::parse_tree_with) over an already extracted
    /// block source slice.
    ///
    /// `source` must be block `block_index`'s text and `start_byte` its
    /// absolute byte start in `index` (the same values
    /// [`parse_tree_with`](Self::parse_tree_with) derives from the rope). A
    /// layout pass that already sliced the block avoids a second rope slice
    /// and a `char_to_byte` lookup per block.
    pub fn parse_tree_with_source(
        &mut self,
        index: &BlockIndex,
        block_index: usize,
        definitions: &crate::DefinitionMap,
        source: &str,
        start_byte: usize,
    ) -> Arc<InlineParse> {
        match self.entry_tree(
            index,
            block_index,
            definitions,
            Some(source),
            Some(start_byte),
        ) {
            Some(tree) => tree,
            None => Arc::new(InlineParse::default()),
        }
    }

    /// Look up block `block_index`'s tree, parsing and inserting it on a miss.
    fn entry_tree(
        &mut self,
        index: &BlockIndex,
        block_index: usize,
        definitions: &crate::DefinitionMap,
        source: Option<&str>,
        start_byte: Option<usize>,
    ) -> Option<Arc<InlineParse>> {
        let block = index.blocks().get(block_index)?;
        let start_byte = match start_byte {
            Some(start_byte) => start_byte,
            None => index.text_buffer().char_to_byte(block.range.start),
        };
        let key = cache_key(index, block, start_byte, definitions);
        if let Some(entry) = self.entries.get(&key) {
            self.hits += 1;
            return Some(Arc::clone(&entry.tree));
        }
        self.misses += 1;
        let owned;
        let source = match source {
            Some(source) => source,
            None => {
                owned = index.text_buffer().slice(block.range.clone());
                &owned
            }
        };
        let tree = Arc::new(parse_block_tree(
            index,
            block_index,
            source,
            start_byte,
            definitions,
            &mut self.frames,
        ));
        self.insert_entry(key, Arc::clone(&tree), None);
        Some(tree)
    }

    /// Insert a parsed entry under `key`, clearing the cache when full (the
    /// existing historical policy: simple and predictable).
    fn insert_entry(
        &mut self,
        key: CacheKey,
        tree: Arc<InlineParse>,
        spans: Option<Arc<[InlineSpan]>>,
    ) {
        if self.entries.len() >= self.max_entries {
            self.entries.clear();
        }
        self.entries.insert(key, CacheEntry { tree, spans });
    }

    /// Cached block parses currently held.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether no block parse is cached.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Maximum number of cached block parses.
    pub fn capacity(&self) -> usize {
        self.max_entries
    }

    /// Cache hits since construction.
    pub fn hits(&self) -> u64 {
        self.hits
    }

    /// Cache misses since construction.
    pub fn misses(&self) -> u64 {
        self.misses
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block_index::BlockKind;
    use crate::decoration::{decorate_block, decorate_block_cached, Reveal};
    use crate::inline::{parse_inline_tree, parse_inlines, LinkTarget};
    use crate::rng::SplitMix64;

    #[test]
    fn accessors_report_the_bounded_state() {
        let index = BlockIndex::new("**strong** and *em*\n");
        let mut cache = InlineCache::with_capacity(2);
        assert_eq!(cache.len(), 0);
        assert!(cache.is_empty());
        assert_eq!(cache.capacity(), 2);
        cache.parse(&index, 0);
        assert_eq!(cache.len(), 1);
        assert!(!cache.is_empty());
        assert!(cache.len() <= cache.capacity());
    }

    #[test]
    fn hit_returns_the_uncached_spans() {
        let index = BlockIndex::new("**strong** and *em* and `code`\n");
        let mut cache = InlineCache::with_capacity(8);
        let first = cache.parse(&index, 0);
        let second = cache.parse(&index, 0);
        assert_eq!(first, second);
        assert_eq!(&*first, &parse_inlines(&index, 0)[..]);
        assert_eq!(cache.hits(), 1);
        assert_eq!(cache.misses(), 1);
    }

    #[test]
    fn hit_returns_the_identical_tree() {
        let index = BlockIndex::new("**strong** and *em* and `code`\n");
        let mut cache = InlineCache::with_capacity(8);
        let first = cache.parse_tree(&index, 0);
        let second = cache.parse_tree(&index, 0);
        assert!(
            Arc::ptr_eq(&first, &second),
            "a hit must return the same Arc, not a copy"
        );
        assert_eq!(*first, parse_inline_tree(&index, 0));
        assert_eq!(cache.hits(), 1);
        assert_eq!(cache.misses(), 1);
    }

    #[test]
    fn parse_tree_with_keys_on_the_passed_map() {
        let index = BlockIndex::new("[a]: /url\n\nuse [a] and *em*\n");
        let mut cache = InlineCache::with_capacity(8);
        let definitions = index.definitions().clone();
        let first = cache.parse_tree_with(&index, 1, &definitions);
        assert_eq!(*first, parse_inline_tree(&index, 1));
        assert_eq!(cache.misses(), 1);
        let second = cache.parse_tree_with(&index, 1, &definitions);
        assert!(Arc::ptr_eq(&first, &second), "a hit returns the same Arc");
        assert_eq!(cache.hits(), 1);
        // The index's own entry point builds the same key for the same map.
        let third = cache.parse_tree(&index, 1);
        assert!(Arc::ptr_eq(&first, &third));
        assert_eq!(cache.misses(), 1);
    }

    #[test]
    fn span_api_stays_a_compatible_view_of_the_tree() {
        let index = BlockIndex::new("[ref]: /u\n\nuse [ref] and *em* `code`\n");
        let mut cache = InlineCache::with_capacity(8);
        for block in 0..index.blocks().len() {
            let tree = cache.parse_tree(&index, block);
            let spans = cache.parse(&index, block);
            assert_eq!(&*spans, &parse_inlines(&index, block)[..], "block {block}");
            assert_eq!(&*spans, &tree.spans[..], "block {block}");
        }
        // The span slice is stored with the entry, not re-derived per hit.
        let first = cache.parse(&index, 0);
        let second = cache.parse(&index, 0);
        assert!(Arc::ptr_eq(&first, &second));
        // Out of range stays an empty list without touching the counters.
        let (hits, misses) = (cache.hits(), cache.misses());
        assert!(cache.parse(&index, 99).is_empty());
        assert_eq!((cache.hits(), cache.misses()), (hits, misses));
    }

    #[test]
    fn editing_one_block_invalidates_only_that_block_for_the_tree() {
        let mut index = BlockIndex::new("para one\n\npara two\n");
        let mut cache = InlineCache::with_capacity(8);
        cache.parse_tree(&index, 0);
        cache.parse_tree(&index, 1);
        assert_eq!(cache.misses(), 2);

        // Replace the second paragraph's text (same length, so block 0's
        // byte start does not move).
        let block = index.blocks()[1].range.clone();
        index.apply_edit(block, "para TWO");

        cache.parse_tree(&index, 0);
        assert_eq!(cache.hits(), 1, "untouched block should hit");
        cache.parse_tree(&index, 1);
        assert_eq!(cache.misses(), 3, "edited block should miss");
    }

    #[test]
    fn changing_a_definition_invalidates_every_tree_entry() {
        let mut index = BlockIndex::new("[a]: /x\n\nuse [a]\n");
        let mut cache = InlineCache::with_capacity(8);
        cache.parse_tree(&index, 0);
        cache.parse_tree(&index, 1);

        let definition = index.blocks()[0].range.clone();
        index.apply_edit(definition, "[a]: /y");

        cache.parse_tree(&index, 0);
        cache.parse_tree(&index, 1);
        assert_eq!(cache.hits(), 0);
        assert_eq!(cache.misses(), 4);
    }

    /// Epoch of the first reference link in `parse`.
    fn reference_epoch(parse: &InlineParse) -> Option<u64> {
        parse.links.iter().find_map(|info| match &info.target {
            LinkTarget::Reference { def_epoch, .. } => *def_epoch,
            _ => None,
        })
    }

    #[test]
    fn unshadowing_an_identical_definition_invalidates_cached_epochs() {
        // Two definitions resolve to the same target but have different bytes,
        // so the first shadows the second. Turning the first into a heading
        // (same length: no byte start moves) unshadows the second. Resolution
        // is unchanged - the fingerprint stays equal - but the epoch embedded
        // in the cached tree moves to the other owning block.
        let mut index = BlockIndex::new("[a]: /x\n\n[a]: /x \n\nuse [a]\n");
        let mut cache = InlineCache::with_capacity(8);
        let first = cache.parse_tree(&index, 2);
        let epoch_before = reference_epoch(&first).expect("a resolved reference");
        assert_eq!(
            Some(epoch_before),
            index.definitions().epoch("a"),
            "the cached epoch is the effective definition's"
        );
        let fingerprint = index.definitions().fingerprint();

        let range = block_content(&index, 0);
        index.apply_edit(range, "# a: /x");
        assert_eq!(
            index.definitions().fingerprint(),
            fingerprint,
            "resolution is unchanged, so a fingerprint-only key would hit"
        );
        assert_ne!(
            index.definitions().epoch("a"),
            Some(epoch_before),
            "attribution moved to the second definition"
        );

        let cached = cache.parse_tree(&index, 2);
        let uncached = parse_inline_tree(&index, 2);
        assert_eq!(*cached, uncached, "the cached epoch must not be stale");
        assert_ne!(reference_epoch(&cached), Some(epoch_before));
    }

    #[test]
    fn editing_one_block_invalidates_only_that_block() {
        let mut index = BlockIndex::new("para one\n\npara two\n");
        let mut cache = InlineCache::with_capacity(8);
        cache.parse(&index, 0);
        cache.parse(&index, 1);
        assert_eq!(cache.misses(), 2);

        // Replace the second paragraph's text.
        let block = index.blocks()[1].range.clone();
        index.apply_edit(block, "para TWO");

        cache.parse(&index, 0);
        assert_eq!(cache.hits(), 1, "untouched block should hit");
        cache.parse(&index, 1);
        assert_eq!(cache.misses(), 3, "edited block should miss");
    }

    #[test]
    fn changing_a_definition_invalidates_every_entry() {
        let mut index = BlockIndex::new("[a]: /x\n\nuse [a]\n");
        let mut cache = InlineCache::with_capacity(8);
        cache.parse(&index, 0);
        cache.parse(&index, 1);

        let definition = index.blocks()[0].range.clone();
        index.apply_edit(definition, "[a]: /y");

        cache.parse(&index, 0);
        cache.parse(&index, 1);
        assert_eq!(cache.hits(), 0);
        assert_eq!(cache.misses(), 4);
    }

    #[test]
    fn a_multibyte_prefix_edit_does_not_serve_stale_spans() {
        // `a` -> `Σ` keeps the char count, so the block keeps its id and char
        // start, but the byte length grows: every later block's byte start
        // moves. The key must be the byte start, not the char start.
        let mut index = BlockIndex::new("a\n\n*x*\n");
        let mut cache = InlineCache::with_capacity(8);
        let warm = cache.parse(&index, 1);
        assert_eq!(&*warm, &parse_inlines(&index, 1)[..]);
        assert_eq!(index.blocks()[1].range.start, 3);

        index.apply_edit(0..1, "Σ");
        assert_eq!(
            index.blocks()[1].range.start,
            3,
            "the char start survives the edit"
        );
        assert_eq!(
            index
                .text_buffer()
                .char_to_byte(index.blocks()[1].range.start),
            4,
            "the byte start moved by one"
        );

        let cached = cache.parse(&index, 1);
        let uncached = parse_inlines(&index, 1);
        assert_eq!(
            &*cached,
            &uncached[..],
            "a hit must equal an uncached parse"
        );

        let text = index
            .text_buffer()
            .slice(0..index.text_buffer().len_chars());
        for span in cached.iter() {
            assert!(
                span.range.end <= text.len(),
                "{span:?} out of bounds of {text:?}"
            );
            assert!(text.is_char_boundary(span.range.start), "{span:?}");
            assert!(text.is_char_boundary(span.range.end), "{span:?}");
        }
    }

    #[test]
    fn length_changing_edits_stay_correct_but_miss_the_suffix() {
        let mut index = BlockIndex::new("aaa\n\nbbb *x*\n\nccc *y*\n");
        let mut cache = InlineCache::with_capacity(8);
        for block in 0..index.blocks().len() {
            let cached = cache.parse(&index, block);
            assert_eq!(&*cached, &parse_inlines(&index, block)[..]);
        }
        assert_eq!((cache.hits(), cache.misses()), (0, 3));

        // Grow the middle block by one char: the last block keeps its id and
        // content but its absolute start shifts, so it misses too.
        let middle = index.blocks()[1].range.clone();
        index.apply_edit(middle, "bbb *xx*\n");
        for block in 0..index.blocks().len() {
            let cached = cache.parse(&index, block);
            let uncached = parse_inlines(&index, block);
            assert_eq!(&*cached, &uncached[..], "block {block}");
        }
        assert_eq!(
            (cache.hits(), cache.misses()),
            (1, 5),
            "only the untouched prefix hits; the shifted suffix misses"
        );
    }

    const SKELETON: &str = "# title\n\nalpha *a* [g]\n\n- beta **b**\n\n> gamma `c`\n\n\
                           delta [g]\n\n[g]: /g\n\nepsilon ~~e~~\n";

    /// Content range of a block, excluding its trailing line break, so an edit
    /// never deletes the separator that keeps the document multi-block.
    fn block_content(index: &BlockIndex, block: usize) -> std::ops::Range<usize> {
        let mut range = index.blocks()[block].range.clone();
        while range.end > range.start
            && matches!(
                index.text_buffer().char_at(range.end - 1),
                Some('\n' | '\r')
            )
        {
            range.end -= 1;
        }
        range
    }

    /// Replace a random subrange of one block's content with random
    /// non-newline text, so the multi-block skeleton survives the edit.
    fn edit_inside_block(
        index: &mut BlockIndex,
        block: usize,
        rng: &mut SplitMix64,
        alphabet: &[char],
    ) {
        let range = block_content(index, block);
        let start = range.start + rng.below(range.end - range.start + 1);
        let end = start + rng.below(range.end - start + 1);
        let replacement: String = (0..rng.below(5))
            .map(|_| alphabet[rng.below(alphabet.len())])
            .collect();
        index.apply_edit(start..end, &replacement);
    }

    #[test]
    fn stays_bounded_and_agrees_with_uncached_parses_under_random_edits() {
        // A fixed multi-block skeleton keeps a suffix around, so edits exercise
        // middle blocks and multi-block ranges instead of collapsing to one
        // block. Every block is probed after every edit.
        let mut index = BlockIndex::new(SKELETON);
        let mut cache = InlineCache::with_capacity(16);
        let mut rng = SplitMix64::new(0xC0FF_EE00);
        let alphabet = ['a', 'b', '*', '[', ']', '(', ')', ' ', '|', 'Σ', '🙂'];
        let mut total_hits = 0u64;
        let mut multi_block_hits = 0u64;

        for step in 0..200 {
            let blocks = index.blocks().len();
            let op = rng.below(100);
            if op < 55 && blocks > 0 {
                // In-block edit: middle blocks included.
                let block = rng.below(blocks);
                edit_inside_block(&mut index, block, &mut rng, &alphabet);
            } else if op < 80 && blocks > 1 {
                // Multi-block edit: replace from inside one block to inside a
                // later one (sometimes restoring a block separator).
                let first = rng.below(blocks - 1);
                let last = first + 1 + rng.below(blocks - first - 1);
                let first_range = block_content(&index, first);
                let last_range = block_content(&index, last);
                let start = first_range.start + rng.below(first_range.end - first_range.start + 1);
                let end = last_range.start + rng.below(last_range.end - last_range.start + 1);
                let mut replacement: String = (0..rng.below(6))
                    .map(|_| alphabet[rng.below(alphabet.len())])
                    .collect();
                if rng.below(2) == 0 {
                    replacement.push_str("\n\n");
                }
                index.apply_edit(start..end, &replacement);
            } else if op < 90 {
                // Add a definition: changes the definition identity.
                let at = index.text_buffer().len_chars();
                index.apply_edit(at..at, &format!("\n\n[added-{step}]: /added\n"));
            } else if let Some(block) = index
                .blocks()
                .iter()
                .position(|block| block.leaf == BlockKind::ReferenceDefinition)
            {
                // Remove a definition block.
                let range = index.blocks()[block].range.clone();
                index.apply_edit(range, "");
            }

            if index.blocks().len() < 3 {
                // A merge shrank the document; restart from the skeleton so the
                // run keeps exercising multi-block suffixes. The cache is kept,
                // so this also probes reuse across a rebuilt index.
                index = BlockIndex::new(SKELETON);
            }

            let text = index
                .text_buffer()
                .slice(0..index.text_buffer().len_chars());
            let hits_before = cache.hits();
            for block in 0..index.blocks().len() {
                let cached = cache.parse(&index, block);
                let uncached = parse_inlines(&index, block);
                assert_eq!(
                    &*cached,
                    &uncached[..],
                    "step {step}, block {block} of {text:?}"
                );
                for span in cached.iter() {
                    assert!(
                        span.range.end <= text.len(),
                        "step {step}: {span:?} out of bounds of {text:?}"
                    );
                    assert!(
                        text.is_char_boundary(span.range.start),
                        "step {step}: {span:?} splits a char in {text:?}"
                    );
                    assert!(
                        text.is_char_boundary(span.range.end),
                        "step {step}: {span:?} splits a char in {text:?}"
                    );
                }
            }
            let step_hits = cache.hits() - hits_before;
            total_hits += step_hits;
            if index.blocks().len() >= 3 {
                multi_block_hits += step_hits;
            }
            assert!(cache.len() <= cache.capacity());
        }

        assert!(
            total_hits >= 100,
            "the randomized run barely exercised the hit path: {total_hits} hits"
        );
        assert!(
            multi_block_hits > 0,
            "no hit was recorded while the document had several blocks"
        );
    }

    #[test]
    fn seeded_interleaving_of_edits_carets_and_cached_decoration() {
        // Interleave random edits, random carets and both decoration entry
        // points, and require the cached path to agree with the uncached one
        // and both to agree with a fresh parse after every step.
        let mut index = BlockIndex::new(SKELETON);
        let mut cache = InlineCache::with_capacity(16);
        let mut rng = SplitMix64::new(0xDEC0_CAFE);
        let alphabet = ['a', 'b', '*', '[', ']', '(', ')', ' ', '|', 'Σ', '🙂'];
        let mut tree_checks = 0u64;
        let mut decoration_checks = 0u64;
        let mut decoration_misses = 0u64;
        let mut decorations_with_markers = 0u64;

        for step in 0..160 {
            let blocks = index.blocks().len();
            let op = rng.below(100);
            if op < 50 && blocks > 0 {
                let block = rng.below(blocks);
                edit_inside_block(&mut index, block, &mut rng, &alphabet);
            } else if op < 70 && blocks > 1 {
                let first = rng.below(blocks - 1);
                let last = first + 1 + rng.below(blocks - first - 1);
                let first_range = block_content(&index, first);
                let last_range = block_content(&index, last);
                let start = first_range.start + rng.below(first_range.end - first_range.start + 1);
                let end = last_range.start + rng.below(last_range.end - last_range.start + 1);
                let replacement: String = (0..rng.below(6))
                    .map(|_| alphabet[rng.below(alphabet.len())])
                    .collect();
                index.apply_edit(start..end, &replacement);
            } else if op < 85 {
                let at = index.text_buffer().len_chars();
                index.apply_edit(at..at, &format!("\n\n[interleaved-{step}]: /x\n"));
            } else if let Some(block) = index
                .blocks()
                .iter()
                .position(|block| block.leaf == BlockKind::ReferenceDefinition)
            {
                let range = index.blocks()[block].range.clone();
                index.apply_edit(range, "");
            }

            if index.blocks().is_empty() {
                index = BlockIndex::new(SKELETON);
            }

            for block in 0..index.blocks().len() {
                let caret_chars = index.text_buffer().len_chars();
                let caret = index.text_buffer().char_to_byte(rng.below(caret_chars + 1));
                let reveal = if rng.below(3) == 0 {
                    Reveal::NONE
                } else {
                    Reveal::caret(caret)
                };

                // Randomize which entry point warms the block, so the cached
                // decoration path records both misses (it runs first) and
                // hits (the tree already warmed it).
                let misses_before = cache.misses();
                let (cached, tree) = if rng.below(2) == 0 {
                    let cached = decorate_block_cached(&mut cache, &index, block, reveal);
                    decoration_misses += u64::from(cache.misses() > misses_before);
                    (cached, cache.parse_tree(&index, block))
                } else {
                    let tree = cache.parse_tree(&index, block);
                    let cached = decorate_block_cached(&mut cache, &index, block, reveal);
                    decoration_misses += u64::from(cache.misses() > misses_before);
                    (cached, tree)
                };

                assert_eq!(
                    *tree,
                    parse_inline_tree(&index, block),
                    "step {step}, block {block}: cached tree differs from a fresh parse"
                );
                tree_checks += 1;

                let uncached = decorate_block(&index, block, reveal);
                assert_eq!(
                    cached, uncached,
                    "step {step}, block {block}, caret {caret:?}: cached decoration differs"
                );
                decoration_checks += 1;
                if cached
                    .iter()
                    .any(|piece| matches!(&piece.kind, crate::decoration::PieceKind::Hidden { .. }))
                {
                    decorations_with_markers += 1;
                }
            }
            assert!(cache.len() <= cache.capacity());
        }

        assert!(
            tree_checks >= 300,
            "the interleaving barely checked trees: {tree_checks}"
        );
        assert!(
            decoration_checks >= 300,
            "the interleaving barely checked decoration: {decoration_checks}"
        );
        assert!(
            decoration_misses > 0,
            "the cached decoration path never missed; the miss path is untested"
        );
        assert!(
            decorations_with_markers > 0,
            "no checked decoration hid a marker; the run is vacuous"
        );
        assert!(cache.hits() > 0, "the cached path never hit");
    }
}
