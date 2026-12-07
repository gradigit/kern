//! Incremental block-index invariant.
//!
//! After every edit, the incrementally maintained index must be identical to
//! a freshly built one: same block kinds, source ranges and container stacks
//! (ids are intentionally not comparable).

use std::ops::Range;

use kern_core::rng::SplitMix64;
use kern_core::{BlockIndex, BlockKind, Container};

/// Byte offset of char `char_idx` in `text` (saturating at the end).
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

/// Compare an incrementally maintained index against a fresh one built from
/// `text`, including the per-block container stacks, leaf kinds and content
/// hashes.
fn assert_matches_fresh(index: &BlockIndex, text: &str, context: &str) {
    let fresh = BlockIndex::new(text);
    assert_eq!(normalized(index), normalized(&fresh), "{context}");
    assert_eq!(
        index.text_buffer().to_string(),
        text,
        "buffer diverged: {context}"
    );

    // The public contract also holds structurally.
    let mut previous_end = 0usize;
    let mut ids = std::collections::HashSet::new();
    for block in index.blocks() {
        assert!(block.range.start <= block.range.end);
        assert!(block.range.end <= index.text_buffer().len_chars());
        assert!(previous_end <= block.range.start, "overlap: {context}");
        assert!(ids.insert(block.id), "duplicate block id: {context}");
        previous_end = block.range.end;
    }
    // `full_parse` agrees with the fresh index as well.
    let full: Vec<(BlockKind, BlockKind, Range<usize>, u64)> = index
        .full_parse()
        .iter()
        .map(|block| {
            (
                block.kind,
                block.leaf,
                block.range.clone(),
                block.content_hash,
            )
        })
        .collect();
    let fresh_blocks: Vec<(BlockKind, BlockKind, Range<usize>, u64)> = fresh
        .blocks()
        .iter()
        .map(|block| {
            (
                block.kind,
                block.leaf,
                block.range.clone(),
                block.content_hash,
            )
        })
        .collect();
    assert_eq!(full, fresh_blocks, "full_parse diverged: {context}");
}

/// Replay `edits` against both a shadow string and the index, checking the
/// invariant after each one.
fn replay(initial: &str, edits: &[(Range<usize>, &str)]) {
    let mut shadow = initial.to_string();
    let mut index = BlockIndex::new(&shadow);
    assert_matches_fresh(&index, &shadow, "initial");
    for (step, (range, replacement)) in edits.iter().enumerate() {
        let start = char_to_byte(&shadow, range.start);
        let end = char_to_byte(&shadow, range.end);
        shadow.replace_range(start..end, replacement);
        index.apply_edit(range.clone(), replacement);
        assert_matches_fresh(
            &index,
            &shadow,
            &format!("edit {step}: {range:?} <- {replacement:?}"),
        );
    }
}

#[test]
fn edit_on_empty_document() {
    replay(
        "",
        &[
            (0..0, "# hi\n"),
            (5..5, "\npara"),
            (0..2, ""),
            (9..11, "!!"),
        ],
    );
}

#[test]
fn edits_at_start_middle_and_end() {
    replay(
        "# Title\n\nfirst para\n\nsecond para\n",
        &[
            (0..2, ""),            // start
            (10..10, " inserted"), // middle
            (25..25, "\ntail\n"),  // end
            (0..0, "```\n"),       // opens a fence over everything
            (30..30, "```\n"),     // closes it again
        ],
    );
}

#[test]
fn edit_spanning_multiple_blocks() {
    replay(
        "one\n\ntwo\n\nthree\n",
        &[
            (0..10, "ONE\n\nTWO\n"),
            (0..4, ""),
            (5..12, "# heading\n\n- item\n"),
        ],
    );
}

#[test]
fn opening_and_closing_a_fence() {
    replay(
        "para\n\nafter\n",
        &[
            (5..5, "```\n"),     // fence opens, swallows `after`
            (5..5, "```\n"),     // an empty fence pair
            (9..9, "```rust\n"), // opens again
            (20..20, "```\n"),   // closes
        ],
    );
}

#[test]
fn setext_promotion_and_demotion() {
    replay(
        "title\n\nbody\n",
        &[
            (6..6, "===\n"), // title becomes an H1
            (6..9, "---"),   // ... and now an H2
            (6..10, ""),     // demoted back to a paragraph
        ],
    );
}

#[test]
fn table_start_and_end() {
    replay(
        "| a | b |\n\npara\n",
        &[
            (10..10, "|---|---|\n"), // delimiter turns the header into a table
            (0..0, "intro\n"),       // paragraph before the table
            (20..21, "x"),           // a non-pipe line ends the table
        ],
    );
}

#[test]
fn list_items_and_nesting() {
    replay(
        "- one\n- two\n",
        &[
            (7..7, "  - nested\n"), // nest under item two
            (7..9, ""),             // outdent
            (0..2, "1."),           // ordered marker
            (0..0, "> "),           // quote around the list
        ],
    );
}

#[test]
fn blockquote_nesting() {
    replay(
        "> outer\n",
        &[
            (2..2, "> "), // nested quote
            (0..2, ""),   // remove the outer marker
            (0..0, "> "), // put it back
            (5..5, "\n> more"),
        ],
    );
}

#[test]
fn crlf_documents() {
    replay(
        "# Title\r\n\r\npara one\r\npara two\r\n",
        &[
            (9..9, "\r\n"),
            (12..14, ""),
            (0..0, "```\r\n"),
            (40..40, "```\r\n"),
        ],
    );
}

/// The five validated repros from the adversarial review
/// (`.swarm/units/KU-win-004/reviews/adversarial.md`), kept exactly as
/// reported so they can never regress.
#[test]
fn adversarial_repros_match_fresh_parse() {
    let cases: &[(&str, &str, Range<usize>, &str)] = &[
        // F-AR-001: convergence must compare the full parser state.
        ("F-AR-001 A table promotion", "- a\n|\n-|\n", 2..3, "\n"),
        (
            "F-AR-001 B lazy paragraph then HTML",
            "para\n- [x] done\n-x\n\t<div>a\rb\n",
            18..18,
            "````\n",
        ),
        (
            "F-AR-001 C quote pushed on block-start line",
            "#\n>\nb\n",
            0..0,
            ">",
        ),
        // F-AR-002: a blank line does not end lists or indented code.
        ("F-AR-002 A list re-engagement", "-\n\n x\n", 3..3, " "),
        (
            "F-AR-002 B indented code continuation",
            "    code\n\ntext\n",
            10..10,
            "    ",
        ),
    ];
    for (name, initial, range, replacement) in cases {
        let mut shadow = initial.to_string();
        let start = char_to_byte(&shadow, range.start);
        let end = char_to_byte(&shadow, range.end);
        shadow.replace_range(start..end, replacement);
        let mut index = BlockIndex::new(initial);
        index.apply_edit(range.clone(), replacement);
        assert_matches_fresh(&index, &shadow, name);
    }
}

/// Markdown-heavy alphabet: metacharacters, line endings and non-ASCII.
const ALPHABET: &[char] = &[
    'a', 'b', 'x', '1', '2', ' ', '\n', '\r', '\t', '#', '-', '*', '>', '`', '~', '|', ':', '[',
    ']', '(', ')', '<', '>', '=', '_', '.', 'é', '中', '🙂',
];

const SEED_DOC: &str = "# Title\n\n- item one\n- [x] task\n\n> quote\n> > nested\n\n```rust\nfn main() {}\n```\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n[ref]: /url\n\nparagraph with é中🙂 and *emphasis*\n";

fn random_fragment(rng: &mut SplitMix64, max_len: usize) -> String {
    let len = 1 + rng.below(max_len);
    (0..len)
        .map(|_| ALPHABET[rng.below(ALPHABET.len())])
        .collect()
}

/// Seeded randomized invariant: >= 500 arbitrary edits, incremental == full
/// after every single one.
#[test]
fn randomized_edits_match_full_parse() {
    const EDITS: usize = 600;
    for seed in [0x005E_EDB10C_u64, 0xDEAD_BEEF_1234] {
        let mut rng = SplitMix64::new(seed);
        let mut shadow = SEED_DOC.to_string();
        let mut index = BlockIndex::new(&shadow);
        for step in 0..EDITS {
            let len = shadow.chars().count();
            let insert = len < 32 || rng.below(100) < 55;
            let (range, replacement) = if insert {
                let at = rng.below(len + 1);
                (at..at, random_fragment(&mut rng, 8))
            } else if rng.below(100) < 50 {
                let at = rng.below(len);
                let count = 1 + rng.below((len - at).min(16));
                (at..at + count, String::new())
            } else {
                // Replacement edits: remove a range and insert new text.
                let at = rng.below(len);
                let count = rng.below((len - at).min(8));
                (at..at + count, random_fragment(&mut rng, 4))
            };
            let start = char_to_byte(&shadow, range.start);
            let end = char_to_byte(&shadow, range.end);
            shadow.replace_range(start..end, &replacement);
            index.apply_edit(range, &replacement);
            assert_matches_fresh(&index, &shadow, &format!("seed {seed:#x}, step {step}"));
        }
    }
}

/// The random walk also starts from an empty document in the second seed.
#[test]
fn randomized_edits_from_empty_document() {
    const EDITS: usize = 600;
    let mut rng = SplitMix64::new(0x000A_11CE_5EED);
    let mut shadow = String::new();
    let mut index = BlockIndex::new("");
    for step in 0..EDITS {
        let len = shadow.chars().count();
        let insert = len < 32 || rng.below(100) < 60;
        let (range, replacement) = if insert {
            let at = rng.below(len + 1);
            (at..at, random_fragment(&mut rng, 6))
        } else if rng.below(100) < 50 {
            let at = rng.below(len);
            let count = 1 + rng.below((len - at).min(10));
            (at..at + count, String::new())
        } else {
            let at = rng.below(len);
            let count = rng.below((len - at).min(5));
            (at..at + count, random_fragment(&mut rng, 3))
        };
        let start = char_to_byte(&shadow, range.start);
        let end = char_to_byte(&shadow, range.end);
        shadow.replace_range(start..end, &replacement);
        index.apply_edit(range, &replacement);
        assert_matches_fresh(&index, &shadow, &format!("step {step}"));
    }
}
