//! Bounded cache of inline spans.
//!
//! Parsing every block's inlines on every render is wasteful: a block's spans
//! only change when its content, its position, the document's reference
//! definitions, or the parser itself change. [`InlineCache`] keys entries by
//! exactly those inputs and reuses the result otherwise, with hit/miss
//! accounting for the benchmark and tests.

use std::collections::HashMap;
use std::sync::Arc;

use crate::block_index::BlockIndex;
use crate::inline::{parse_inlines_with, InlineSpan};

/// Version of the inline span algorithm.
///
/// Bump this whenever span output changes for the same input, so cached
/// entries from an older parser can never be reused.
pub const INLINE_PARSER_VERSION: u16 = 1;

/// Everything a cached span list depends on.
///
/// `start_byte` is the block's start as a UTF-8 **byte** offset, the same
/// coordinate system as the cached [`InlineSpan`] ranges. The byte start
/// depends on the byte lengths of every earlier block, so keying on the char
/// start would serve stale spans after an edit that keeps the char count but
/// changes the byte length (`a` -> `Σ`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct CacheKey {
    block_id: u64,
    content_hash: u64,
    start_byte: usize,
    definitions: u64,
    parser: u16,
}

/// A bounded cache of per-block inline spans.
///
/// Entries are keyed by the block's identity and content hash, its start
/// **byte** offset (spans are absolute document byte offsets), the document's
/// definitions fingerprint, and [`INLINE_PARSER_VERSION`]. A changed block, a
/// moved block, a changed reference definition, or a parser version bump all
/// miss; nothing else does.
///
/// # Length-changing edits
///
/// An edit that changes the document's length shifts the start offset of every
/// later block, so those blocks miss even when their content is unchanged.
/// That is conservative and always correct - the cached spans are absolute and
/// would otherwise be stale - but it means the hit rate after such an edit is
/// limited to the untouched prefix. Storing spans block-relative and rebasing
/// them on hit would recover the suffix; until then the suffix miss is the
/// documented behavior.
///
/// # Sharing and lifetimes
///
/// `InlineCache` is `Send + Sync` (it holds a `HashMap<CacheKey,
/// Arc<[InlineSpan]>>` and counters), but every operation takes `&mut self`, so
/// one owner uses it at a time and concurrent use needs external locking.
/// Returned spans are immutable `Arc`s and stay valid after the cache clears or
/// evicts their entry: `max_entries` bounds cached entries, not live span lists
/// or their bytes.
///
/// When the cache is full it is cleared rather than evicted one by one -
/// simple, predictable, and cheap enough until measurements justify LRU.
#[derive(Debug)]
pub struct InlineCache {
    entries: HashMap<CacheKey, Arc<[InlineSpan]>>,
    max_entries: usize,
    hits: u64,
    misses: u64,
}

impl Default for InlineCache {
    fn default() -> Self {
        Self::with_capacity(4096)
    }
}

impl InlineCache {
    /// A cache holding at most `max_entries` span lists (minimum 1).
    pub fn with_capacity(max_entries: usize) -> Self {
        Self {
            entries: HashMap::new(),
            max_entries: max_entries.max(1),
            hits: 0,
            misses: 0,
        }
    }

    /// Inline spans of block `block_index`, from the cache when possible.
    ///
    /// Returns an empty list when the index has no such block.
    pub fn parse(&mut self, index: &BlockIndex, block_index: usize) -> Arc<[InlineSpan]> {
        let Some(block) = index.blocks().get(block_index) else {
            return Arc::from(Vec::new());
        };
        let key = CacheKey {
            block_id: block.id,
            content_hash: block.content_hash,
            // Spans are byte offsets, so the key's start must be one too:
            // a same-char-count edit can still move every later byte start.
            start_byte: index.text_buffer().char_to_byte(block.range.start),
            definitions: index.definitions().fingerprint(),
            parser: INLINE_PARSER_VERSION,
        };
        if let Some(spans) = self.entries.get(&key) {
            self.hits += 1;
            return Arc::clone(spans);
        }
        self.misses += 1;
        let spans: Arc<[InlineSpan]> =
            parse_inlines_with(index, block_index, index.definitions()).into();
        if self.entries.len() >= self.max_entries {
            self.entries.clear();
        }
        self.entries.insert(key, Arc::clone(&spans));
        spans
    }

    /// Cached span lists currently held.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether no span list is cached.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Maximum number of cached span lists.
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
    use crate::inline::parse_inlines;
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
                // Add a definition: changes the definitions fingerprint.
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
}
