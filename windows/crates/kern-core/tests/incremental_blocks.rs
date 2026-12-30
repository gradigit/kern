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
        let before = index.clone();
        let start = char_to_byte(&shadow, range.start);
        let end = char_to_byte(&shadow, range.end);
        shadow.replace_range(start..end, replacement);
        index.apply_edit(range.clone(), replacement);
        assert_matches_fresh(
            &index,
            &shadow,
            &format!("edit {step}: {range:?} <- {replacement:?}"),
        );
        assert_reparse_contract(
            &before,
            &index,
            &format!("edit {step}: {range:?} <- {replacement:?}"),
        );
    }
}

/// The reparse-range contract: every block outside
/// [`BlockIndex::last_reparse_range`] is the pre-edit block (same id, kind,
/// leaf, containers and content hash) with its char range shifted by the
/// edit's net char delta.
fn assert_reparse_contract(before: &BlockIndex, after: &BlockIndex, context: &str) {
    let reparsed = after
        .last_reparse_range()
        .expect("an edit records its reparse range");
    assert!(
        reparsed.start <= reparsed.end && reparsed.end <= after.blocks().len(),
        "{context}: invalid reparse range {reparsed:?} of {} blocks",
        after.blocks().len()
    );
    let edit = after.last_edit().expect("an edit is recorded");
    let delta = edit.inserted.chars().count() as isize - edit.removed.chars().count() as isize;
    let before_blocks = before.blocks();
    let after_blocks = after.blocks();
    let unchanged = |old: &kern_core::Block, new: &kern_core::Block, context: &str| {
        assert_eq!(new.id, old.id, "{context}");
        assert_eq!(new.kind, old.kind, "{context}");
        assert_eq!(new.leaf, old.leaf, "{context}");
        assert_eq!(new.container_path(), old.container_path(), "{context}");
        assert_eq!(new.content_hash, old.content_hash, "{context}");
    };
    for position in 0..reparsed.start {
        unchanged(
            &before_blocks[position],
            &after_blocks[position],
            &format!("{context}: prefix block {position}"),
        );
        assert_eq!(
            after_blocks[position].range, before_blocks[position].range,
            "{context}: prefix block {position} range"
        );
    }
    let suffix = after_blocks.len() - reparsed.end;
    assert!(
        suffix <= before_blocks.len(),
        "{context}: the reparse range keeps more suffix blocks than existed"
    );
    let old_suffix = before_blocks.len() - suffix;
    assert!(
        old_suffix >= reparsed.start,
        "{context}: reparse range {reparsed:?} overlaps the retained suffix"
    );
    for offset in 0..suffix {
        let old = &before_blocks[old_suffix + offset];
        let new = &after_blocks[reparsed.end + offset];
        unchanged(old, new, &format!("{context}: suffix block {offset}"));
        assert_eq!(
            new.range.start as isize,
            old.range.start as isize + delta,
            "{context}: suffix block {offset} start"
        );
        assert_eq!(
            new.range.end as isize,
            old.range.end as isize + delta,
            "{context}: suffix block {offset} end"
        );
    }
}

#[test]
fn last_reparse_range_is_none_before_any_edit() {
    let index = BlockIndex::new("# title\n\npara\n");
    assert_eq!(index.last_reparse_range(), None);
}

#[test]
fn a_local_edit_reparse_range_is_small() {
    let document = "# head\n\nparagraph one\n\n- item\n- item\n\nparagraph two\n\n".repeat(40);
    let mut index = BlockIndex::new(&document);
    let before = index.clone();
    let middle = index.blocks().len() / 2;
    let target = (middle..index.blocks().len())
        .chain(0..middle)
        .find(|&block| index.blocks()[block].kind == BlockKind::Paragraph)
        .expect("the document has paragraphs");
    let at = index.blocks()[target].range.start + index.blocks()[target].range.len() / 2;
    index.apply_edit(at..at, "x");
    let range = index.last_reparse_range().expect("an edit records a range");
    // Backward the scan resumes at a checkpoint (at most one interval before
    // the edit); forward it stops at the first convergeable block or matching
    // checkpoint, which in a list-heavy region can be the next checkpoint.
    // The checkpoint interval is 32 blocks in the implementation, so two
    // intervals bound a local edit here.
    assert!(
        range.len() <= 64,
        "a local edit reparsed {range:?} of {} blocks",
        index.blocks().len()
    );
    assert_reparse_contract(&before, &index, "local edit");
}

#[test]
fn a_fence_opener_reparse_range_reaches_the_last_affected_block() {
    let document: String = (0..100).map(|i| format!("paragraph {i}\n\n")).collect();
    let mut index = BlockIndex::new(&document);
    let before = index.clone();
    let at = index.blocks()[50].range.start;
    index.apply_edit(at..at, "```\n");
    let range = index.last_reparse_range().expect("an edit records a range");
    assert_eq!(
        range.end,
        index.blocks().len(),
        "the fence swallows every following block, so the reparse must reach the end"
    );
    assert_reparse_contract(&before, &index, "fence opener");
}

#[test]
fn a_container_change_reparse_range_covers_the_list() {
    let document = "intro\n\n- one\n- two\n- three\n- four\n\noutro\n\n".repeat(20);
    let mut index = BlockIndex::new(&document);
    let before = index.clone();
    let target = (0..index.blocks().len())
        .find(|&block| index.blocks()[block].kind == BlockKind::UnorderedList)
        .expect("the document has list items");
    let at = index.blocks()[target].range.start;
    index.apply_edit(at..at, "> ");
    let range = index.last_reparse_range().expect("an edit records a range");
    assert!(
        range.start <= target && target < range.end,
        "the edited block {target} is inside {range:?}"
    );
    assert_reparse_contract(&before, &index, "container change");
}

#[test]
fn a_full_rescan_reports_the_whole_document() {
    let mut index = BlockIndex::new("one paragraph\n");
    index.apply_edit(3..3, " edited");
    assert_eq!(
        index.last_reparse_range(),
        Some(0..index.blocks().len()),
        "a scan from the document start to the end is the whole document"
    );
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
fn tabs_promote_and_demote_indented_code_while_typing() {
    for syntax in [
        "## 제목",
        "~~~md",
        "===",
        "1. first",
        "<div>",
        "[a]: /x",
        "---",
    ] {
        replay(
            &format!("a\n\n{syntax}\n\n\tmore\n\nend\n"),
            &[
                (3..3, "\t"),
                (3..4, "    "),
                (3..7, "\t"),
                (2..3, ""),
                (2..2, "\n"),
                (3..4, ""),
            ],
        );
    }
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
            let before = index.clone();
            index.apply_edit(range, &replacement);
            let context = format!("seed {seed:#x}, step {step}");
            assert_matches_fresh(&index, &shadow, &context);
            assert_reparse_contract(&before, &index, &context);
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
        let before = index.clone();
        index.apply_edit(range, &replacement);
        assert_matches_fresh(&index, &shadow, &format!("step {step}"));
        assert_reparse_contract(&before, &index, &format!("step {step}"));
    }
}
