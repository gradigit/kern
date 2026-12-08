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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct CacheKey {
    block_id: u64,
    content_hash: u64,
    start: usize,
    definitions: u64,
    parser: u16,
}

/// A bounded cache of per-block inline spans.
///
/// Entries are keyed by the block's identity and content hash, its start
/// offset (spans are absolute document offsets), the document's definitions
/// fingerprint, and [`INLINE_PARSER_VERSION`]. A changed block, a moved block,
/// a changed reference definition, or a parser version bump all miss; nothing
/// else does. When the cache is full it is cleared rather than evicted one by
/// one - simple, predictable, and cheap enough until measurements justify LRU.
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
            start: block.range.start,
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
    use crate::inline::parse_inlines;
    use crate::rng::SplitMix64;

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
    fn stays_bounded_and_agrees_with_uncached_parses_under_random_edits() {
        let mut index = BlockIndex::new("alpha\n\nbeta **b**\n\ngamma [g]\n\n[g]: /g\n");
        let mut cache = InlineCache::with_capacity(4);
        let mut rng = SplitMix64::new(0xC0FF_EE00);
        let alphabet = ['a', 'b', '*', '[', ']', '(', ')', ' ', '\n', 'Σ', '🙂'];

        for _ in 0..300 {
            let len = index.text_buffer().len_chars();
            let start = rng.below(len + 1);
            let end = (start + rng.below(8)).min(len);
            let replacement: String = (0..rng.below(5))
                .map(|_| alphabet[rng.below(alphabet.len())])
                .collect();
            index.apply_edit(start..end, &replacement);

            let blocks = index.blocks().len();
            if blocks == 0 {
                continue;
            }
            let probe = rng.below(blocks);
            let cached = cache.parse(&index, probe);
            let uncached = parse_inlines(&index, probe);
            assert_eq!(&*cached, &uncached[..]);
            assert!(cache.len() <= cache.capacity());
        }
    }
}
