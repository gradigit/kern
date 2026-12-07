//! Scale check: the block index over the 3.8 MB benchmark fixture must equal a
//! freshly built index (kinds, ranges and container stacks) across seeded
//! edits.

use std::ops::Range;
use std::path::{Path, PathBuf};

use kern_core::rng::SplitMix64;
use kern_core::{BlockIndex, BlockKind, Container};

const FIXTURE: &str = "test-fixtures/native-editor-benchmark.md";

fn fixture_path() -> PathBuf {
    let start = Path::new(env!("CARGO_MANIFEST_DIR"));
    start
        .ancestors()
        .find(|dir| dir.join(FIXTURE).is_file())
        .map(|root| root.join(FIXTURE))
        .unwrap_or_else(|| panic!("fixture {FIXTURE} not found above {}", start.display()))
}

fn char_to_byte(text: &str, char_idx: usize) -> usize {
    text.char_indices()
        .nth(char_idx)
        .map(|(byte, _)| byte)
        .unwrap_or(text.len())
}

type NormalizedBlock = (BlockKind, BlockKind, Range<usize>, Vec<Container>, u64);

fn normalized(index: &BlockIndex) -> Vec<NormalizedBlock> {
    index
        .blocks()
        .iter()
        .map(|block| {
            (
                block.kind,
                block.leaf,
                block.range.clone(),
                block.container_path().to_vec(),
                block.content_hash,
            )
        })
        .collect()
}

fn assert_valid(index: &BlockIndex, context: &str) {
    let len = index.text_buffer().len_chars();
    let mut previous_end = 0usize;
    for block in index.blocks() {
        assert!(block.range.start <= block.range.end);
        assert!(block.range.end <= len);
        assert!(previous_end <= block.range.start, "overlap: {context}");
        previous_end = block.range.end;
    }
}

fn assert_matches_fresh(index: &BlockIndex, text: &str, context: &str) {
    let fresh = BlockIndex::new(text);
    assert_eq!(normalized(index), normalized(&fresh), "{context}");
    assert_valid(index, context);
}

#[test]
fn fixture_index_matches_full_parse_across_edits() {
    let text = std::fs::read_to_string(fixture_path()).expect("read fixture");
    let mut index = BlockIndex::new(&text);
    assert!(
        index.blocks().len() > 1000,
        "suspiciously few blocks: {}",
        index.blocks().len()
    );
    assert_valid(&index, "fresh index");

    let mut rng = SplitMix64::new(0xF1C7_12E5);
    let mut shadow = text;
    // Full parses of a 3.8 MB document are not free; a few seeded edits are
    // enough to exercise convergence and suffix splicing at scale.
    for step in 0..3 {
        let len = shadow.chars().count();
        let at = rng.below(len);
        let end = (at + rng.below(8)).min(len);
        let replacement = ["x", "\n```\n", "\n\n", "- ", "| a |\n|---|\n"][rng.below(5)];
        let start_byte = char_to_byte(&shadow, at);
        let end_byte = char_to_byte(&shadow, end);
        shadow.replace_range(start_byte..end_byte, replacement);
        index.apply_edit(at..end, replacement);
        assert_eq!(index.text_buffer().to_string(), shadow, "step {step}");
        assert_matches_fresh(&index, &shadow, &format!("step {step}"));
    }
}
