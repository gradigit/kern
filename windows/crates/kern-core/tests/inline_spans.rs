//! Seeded randomized inline-span invariants over slices of the benchmark
//! fixture, plus an independent tiling oracle derived from pulldown-cmark.
//!
//! For every block of three seeded fixture slices, the spans returned by
//! [`parse_inlines`] must be non-empty, ordered, non-overlapping, inside the
//! block's byte range and on char boundaries of the document.
//!
//! The oracle checks a stronger, independent property: for every inline
//! construct range that pulldown-cmark reports, the emitted spans inside it
//! must tile it exactly (no gap, no overlap, no crossing span).

use std::collections::BTreeSet;
use std::ops::Range;
use std::path::{Path, PathBuf};

use kern_core::rng::SplitMix64;
use kern_core::{parse_inlines, parse_inlines_in_block, BlockIndex, InlineKind, InlineSpan};
use pulldown_cmark::{Event, Options, Parser, Tag};

const FIXTURE: &str = "test-fixtures/native-editor-benchmark.md";

/// Same explicit GFM option set the core uses.
const GFM: Options = Options::ENABLE_TABLES
    .union(Options::ENABLE_STRIKETHROUGH)
    .union(Options::ENABLE_TASKLISTS);

fn fixture_path() -> PathBuf {
    let start = Path::new(env!("CARGO_MANIFEST_DIR"));
    start
        .ancestors()
        .find(|dir| dir.join(FIXTURE).is_file())
        .map(|root| root.join(FIXTURE))
        .unwrap_or_else(|| panic!("fixture {FIXTURE} not found above {}", start.display()))
}

/// Byte offset of char `char_idx` in `text` (saturating at the end).
fn char_to_byte(text: &str, char_idx: usize) -> usize {
    text.char_indices()
        .nth(char_idx)
        .map(|(byte, _)| byte)
        .unwrap_or(text.len())
}

/// Structural invariants of one block's spans.
fn assert_valid(source: &str, spans: &[InlineSpan]) {
    let mut previous_end = 0;
    for span in spans {
        assert!(
            span.range.start < span.range.end,
            "empty span in {source:?}"
        );
        assert!(
            span.range.end <= source.len(),
            "span {:?} out of {source:?}",
            span.range
        );
        assert!(
            previous_end <= span.range.start,
            "overlapping spans in {source:?}: {spans:?}"
        );
        assert!(
            source.is_char_boundary(span.range.start) && source.is_char_boundary(span.range.end),
            "span {:?} off a char boundary in {source:?}",
            span.range
        );
        previous_end = span.range.end;
    }
}

/// Inline construct ranges according to pulldown-cmark alone.
///
/// This is the independent oracle: it uses only `into_offset_iter` events, not
/// the span-folding code. Autolinks are `Start(Link)` events, so they are
/// included naturally.
fn construct_ranges(source: &str) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    for (event, range) in Parser::new_ext(source, GFM).into_offset_iter() {
        match event {
            Event::Start(
                Tag::Emphasis
                | Tag::Strong
                | Tag::Strikethrough
                | Tag::Link { .. }
                | Tag::Image { .. },
            )
            | Event::Code(_) => ranges.push(range),
            _ => {}
        }
    }
    ranges.sort_by_key(|range| (range.start, range.end));
    ranges.dedup();
    ranges
}

/// Every pulldown construct range must be exactly tiled by the emitted spans.
fn assert_tiles(source: &str, spans: &[InlineSpan]) {
    for construct in construct_ranges(source) {
        let mut cursor = construct.start;
        for span in spans
            .iter()
            .filter(|span| span.range.start < construct.end && construct.start < span.range.end)
        {
            assert!(
                construct.start <= span.range.start && span.range.end <= construct.end,
                "span {span:?} crosses construct {construct:?} in {source:?}"
            );
            assert_eq!(
                span.range.start, cursor,
                "gap/overlap in construct {construct:?} of {source:?}: {spans:?}"
            );
            cursor = span.range.end;
        }
        assert_eq!(
            cursor, construct.end,
            "construct {construct:?} not fully tiled in {source:?}: {spans:?}"
        );
    }
}

fn check(source: &str) -> Vec<InlineSpan> {
    let spans = parse_inlines_in_block(source, 0);
    assert_valid(source, &spans);
    assert_tiles(source, &spans);
    spans
}

#[test]
fn golden_documents_tile_every_construct() {
    let documents = [
        // Plain emphasis/strong nesting.
        "**a *b* c**",
        "***both***",
        // Autolinks followed by other constructs (F-AR-001/F-TR-001 repros).
        "~~<https://x> `c`~~",
        "*<https://x> `c`*",
        "[a <https://x> *b*](u)",
        "[a <a@b.c> *b*](u)",
        "<https://x> *a\\*b*",
        "~~<https://x> ![i](j)~~",
        // Images, links, titles.
        "![a *b*](i \"t\")",
        "[![alt](img)](url)",
        "[x](u \"title\") and <a@b.c>",
        // Code spans suppress inner constructs.
        "`code *not em*`",
        // Escapes split constructs.
        "\\*not em\\* but *em*",
        // Strikes and mixed structures.
        "~~a ~~b~~ c~~",
        "> quoted *em* and `code`\n",
        "- item **strong** [link](u)\n  - nested ~~gone~~\n",
        "| a | b |\n|---|---|\n| `x|y` | *z* |\n",
    ];
    for source in documents {
        let spans = check(source);
        if source.contains("https://") || source.contains("@") {
            assert!(
                spans.iter().any(|span| span.kind == InlineKind::Autolink),
                "autolink not recognized in {source:?}: {spans:?}"
            );
        }
    }
}

/// Markdown-heavy alphabet for the generated oracle fuzz.
const ALPHABET: &[char] = &[
    'a', 'b', ' ', '\n', '\r', '\t', '*', '_', '~', '`', '[', ']', '(', ')', '!', '<', '>', '@',
    ':', '/', '.', '\\', '&', '#', '|', '-', '"', '\'', '=', 'é', '中', '🙂',
];

#[test]
fn seeded_generated_markdown_tiles_every_construct() {
    let mut rng = SplitMix64::new(0xFEED_5EED);
    let mut non_empty = 0usize;
    for _ in 0..2000 {
        let len = rng.below(40);
        let source: String = (0..len)
            .map(|_| ALPHABET[rng.below(ALPHABET.len())])
            .collect();
        let spans = parse_inlines_in_block(&source, 0);
        assert_valid(&source, &spans);
        assert_tiles(&source, &spans);
        non_empty += usize::from(!spans.is_empty());
    }
    assert!(
        non_empty > 100,
        "generator produced too few spans ({non_empty}); the fuzz would be vacuous"
    );
}

#[test]
fn seeded_fixture_slices_keep_span_invariants() {
    let fixture = std::fs::read_to_string(fixture_path()).expect("read fixture");
    let total_chars = fixture.chars().count();
    let mut kinds_seen: BTreeSet<InlineKind> = BTreeSet::new();
    let mut span_count = 0usize;

    for seed in [0x1A2B_3C4D_u64, 0xBEEF_CAFE, 0x5EED_5EED] {
        let mut rng = SplitMix64::new(seed);
        let start_char = rng.below(total_chars.saturating_sub(8192));
        let len = 4096 + rng.below(8192);
        let start_byte = char_to_byte(&fixture, start_char);
        let end_byte = char_to_byte(&fixture, (start_char + len).min(total_chars));
        let slice = &fixture[start_byte..end_byte];
        let index = BlockIndex::new(slice);
        assert!(
            !index.blocks().is_empty(),
            "seed {seed:#x}: empty slice parse"
        );

        for (block_index, block) in index.blocks().iter().enumerate() {
            let spans = parse_inlines(&index, block_index);
            let block_start = index.text_buffer().char_to_byte(block.range.start);
            let block_end = block_start + index.text_buffer().slice(block.range.clone()).len();
            let mut previous_end = block_start;
            for span in &spans {
                let context = format!(
                    "seed {seed:#x}, block {block_index} ({:?}), span {span:?}",
                    block.leaf
                );
                assert!(span.range.start < span.range.end, "empty span: {context}");
                assert!(
                    block_start <= span.range.start && span.range.end <= block_end,
                    "span outside its block ({block_start}..{block_end}): {context}"
                );
                assert!(
                    previous_end <= span.range.start,
                    "overlapping spans: {context}"
                );
                assert!(
                    slice.is_char_boundary(span.range.start)
                        && slice.is_char_boundary(span.range.end),
                    "span not on char boundaries: {context}"
                );
                // Slicing must be valid (it would panic otherwise).
                let _ = &slice[span.range.clone()];
                previous_end = span.range.end;
            }
            kinds_seen.extend(spans.iter().map(|span| span.kind));
            span_count += spans.len();
        }
    }

    assert!(
        span_count > 0,
        "the sampled fixture slices produced no spans"
    );
    assert!(
        kinds_seen.len() >= 3,
        "expected several inline constructs in the fixture, saw {kinds_seen:?}"
    );
}
