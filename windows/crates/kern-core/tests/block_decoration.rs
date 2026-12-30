//! Block-level decoration v2: exact tiling, block-marker roles and
//! line-scoped caret reveal, over targeted shapes and seeded generated
//! documents.
//!
//! The properties checked for every block are independent of how the
//! decoration computes its claims:
//!
//! - **Tiling**: ordered, non-empty, char-boundary pieces exactly covering the
//!   block's byte range.
//! - **Markers are markers**: every `HiddenBlock` range's source matches the
//!   grammar of its role (`>` runs for quotes, list markers, `[ ]` boxes, `#`
//!   runs, table delimiter cells, fence runs, rule characters), and the role
//!   is possible for the block according to the block scanner's public model
//!   (a `QuoteMarker` only in a block with a quote container, a `TableDelimiter`
//!   only in a `Table` leaf, a `Definition` only where the definition map has a
//!   span, ...).
//! - **Line-scoped reveal**: no `HiddenBlock` piece starts on the caret's
//!   line, and a marker byte on another line stays hidden.
//! - **Definitions are never revealed**: no caret turns a definition byte into
//!   text.

use std::ops::Range;
use std::path::{Path, PathBuf};

use kern_core::decoration::{
    decorate_block, BlockMarkerRole, DecorationPiece, PieceKind, Reveal, WidgetKind,
};
use kern_core::rng::SplitMix64;
use kern_core::{BlockIndex, BlockKind, ContainerKind, DefinitionMap};
use pulldown_cmark::{Event, Options, Parser};

const FIXTURE: &str = "test-fixtures/native-editor-benchmark.md";

fn fixture_path() -> PathBuf {
    let start = Path::new(env!("CARGO_MANIFEST_DIR"));
    start
        .ancestors()
        .find(|dir| dir.join(FIXTURE).is_file())
        .map(|root| root.join(FIXTURE))
        .unwrap_or_else(|| panic!("fixture {FIXTURE} not found above {}", start.display()))
}

/// The document's source.
fn source_of(index: &BlockIndex) -> String {
    index.text_buffer().to_string()
}

fn block_range(index: &BlockIndex, block_index: usize) -> Range<usize> {
    index.block_byte_range(block_index).expect("block in range")
}

/// Pieces are ordered, non-empty, on char boundaries and exactly tile
/// `block_range`.
fn assert_tiling(source: &str, block_range: &Range<usize>, pieces: &[DecorationPiece]) {
    let mut cursor = block_range.start;
    for piece in pieces {
        assert_eq!(
            piece.range.start, cursor,
            "gap/overlap at {:?} in {block_range:?}: {pieces:?}",
            piece.range
        );
        assert!(
            piece.range.start < piece.range.end,
            "empty piece in {block_range:?}: {piece:?}"
        );
        assert!(
            piece.range.end <= block_range.end,
            "piece {:?} outside {block_range:?}",
            piece.range
        );
        assert!(
            source.is_char_boundary(piece.range.start) && source.is_char_boundary(piece.range.end),
            "piece {:?} splits a char",
            piece.range
        );
        let _ = &source[piece.range.clone()];
        cursor = piece.range.end;
    }
    assert_eq!(
        cursor, block_range.end,
        "tiling stops at {cursor}, expected {block_range:?}: {pieces:?}"
    );
}

fn hidden_blocks(pieces: &[DecorationPiece]) -> Vec<(Range<usize>, BlockMarkerRole)> {
    pieces
        .iter()
        .filter_map(|piece| match piece.kind {
            PieceKind::HiddenBlock { role } => Some((piece.range.clone(), role)),
            _ => None,
        })
        .collect()
}

fn marker_texts(pieces: &[DecorationPiece]) -> Vec<Range<usize>> {
    pieces
        .iter()
        .filter_map(|piece| match piece.kind {
            PieceKind::Text { styles } if styles.contains(kern_core::StyleSet::MARKER) => {
                Some(piece.range.clone())
            }
            _ => None,
        })
        .collect()
}

fn line_of(index: &BlockIndex, byte: usize) -> usize {
    let buffer = index.text_buffer();
    buffer.char_to_line(buffer.byte_to_char(byte))
}

/// Byte offset just past the line containing `byte`.
fn line_end_byte(index: &BlockIndex, byte: usize) -> usize {
    let buffer = index.text_buffer();
    let line = buffer.char_to_line(buffer.byte_to_char(byte));
    let end = buffer
        .line_to_char(line + 1)
        .unwrap_or_else(|| buffer.len_chars());
    buffer.char_to_byte(end)
}

/// Whether `text` is a bullet or ordered list marker (plus trailing spaces).
fn is_list_marker(text: &str) -> bool {
    let trimmed = text.trim_end_matches([' ', '\t']);
    let mut chars = trimmed.chars();
    match chars.next() {
        Some('-' | '+' | '*') => chars.next().is_none(),
        Some(first) if first.is_ascii_digit() => {
            let digits: String = std::iter::once(first)
                .chain(chars.by_ref())
                .take_while(|ch| ch.is_ascii_digit())
                .collect();
            !digits.is_empty() && digits.len() <= 9 && {
                let rest = &trimmed[digits.len()..];
                rest == "." || rest == ")"
            }
        }
        _ => false,
    }
}

/// Whether `text` is a GFM table delimiter row (leading/trailing pipes
/// allowed, each cell `:?-+:?`).
fn is_delimiter_row(text: &str) -> bool {
    let text = text.trim_end_matches(['\n', '\r']);
    if !text.contains('|') {
        return false;
    }
    let trimmed = text.trim();
    let trimmed = trimmed.strip_prefix('|').unwrap_or(trimmed);
    let trimmed = trimmed.strip_suffix('|').unwrap_or(trimmed);
    trimmed.split('|').all(|cell| {
        let cell = cell.trim();
        let cell = cell.strip_prefix(':').unwrap_or(cell);
        let cell = cell.strip_suffix(':').unwrap_or(cell);
        !cell.is_empty() && cell.chars().all(|ch| ch == '-')
    })
}

fn is_rule(text: &str) -> bool {
    let mut marker = None;
    let mut count = 0;
    for ch in text.chars() {
        match ch {
            ' ' | '\t' | '\r' | '\n' => continue,
            '-' | '*' | '_' => {
                if marker.is_some_and(|prev| prev != ch) {
                    return false;
                }
                marker = Some(ch);
                count += 1;
            }
            _ => return false,
        }
    }
    count >= 3
}

/// The role grammar: the source text of a hidden block marker must look like
/// the marker its role names, and the role must be possible for the block.
fn assert_role(
    source: &str,
    index: &BlockIndex,
    block_index: usize,
    range: &Range<usize>,
    role: BlockMarkerRole,
) {
    let block = &index.blocks()[block_index];
    let text = &source[range.clone()];
    let path = block.container_path();
    let has_quote = path
        .iter()
        .any(|container| container.kind == ContainerKind::BlockQuote);
    let has_list = path
        .iter()
        .any(|container| matches!(container.kind, ContainerKind::List { .. }));
    let has_task = path
        .iter()
        .any(|container| matches!(container.kind, ContainerKind::List { task: true, .. }));
    match role {
        BlockMarkerRole::Callout(_) => panic!("strict decoration projected a callout"),
        BlockMarkerRole::QuoteMarker => {
            assert!(has_quote, "quote marker in a non-quote block: {block:?}");
            assert!(
                text.contains('>') && text.bytes().all(|b| b == b'>' || b == b' ' || b == b'\t'),
                "not a quote marker: {text:?}"
            );
        }
        BlockMarkerRole::ListMarker => {
            assert!(has_list, "list marker in a non-list block: {block:?}");
            assert!(is_list_marker(text), "not a list marker: {text:?}");
        }
        BlockMarkerRole::TaskBox { checked } => {
            assert!(has_task, "task box in a non-task block: {block:?}");
            let bytes = text.as_bytes();
            assert!(
                bytes.len() >= 3
                    && bytes[0] == b'['
                    && matches!(bytes[1], b' ' | b'x' | b'X')
                    && bytes[2] == b']'
                    && bytes[3..].iter().all(|b| *b == b' ' || *b == b'\t'),
                "not a task box: {text:?}"
            );
            assert_eq!(checked, bytes[1] != b' ', "wrong checked state: {text:?}");
        }
        BlockMarkerRole::HeadingHash => {
            assert!(
                matches!(block.leaf, BlockKind::AtxHeading(_)),
                "heading hash outside an ATX heading: {block:?}"
            );
            assert!(
                text.bytes().all(|b| b == b'#' || b == b' ' || b == b'\t'),
                "not a heading hash: {text:?}"
            );
        }
        BlockMarkerRole::SetextUnderline => {
            assert!(
                matches!(block.leaf, BlockKind::SetextHeading(_)),
                "setext underline outside a setext heading: {block:?}"
            );
            let line = text.trim_end_matches(['\r', '\n']);
            assert!(
                line.chars()
                    .all(|ch| ch == '=' || ch == '-' || ch == ' ' || ch == '\t'),
                "not a setext underline: {text:?}"
            );
        }
        BlockMarkerRole::CodeFence => {
            assert_eq!(
                block.leaf,
                BlockKind::FencedCode,
                "fence outside fenced code: {block:?}"
            );
            let trimmed = text.trim_start_matches([' ', '\t']);
            assert!(
                trimmed.starts_with("```") || trimmed.starts_with("~~~"),
                "not a fence: {text:?}"
            );
        }
        BlockMarkerRole::TableDelimiter => {
            assert_eq!(block.leaf, BlockKind::Table, "delimiter outside a table");
            assert!(is_delimiter_row(text), "not a delimiter row: {text:?}");
        }
        BlockMarkerRole::ThematicBreak => {
            assert_eq!(block.leaf, BlockKind::ThematicBreak, "rule outside a break");
            assert!(is_rule(text), "not a rule: {text:?}");
        }
        BlockMarkerRole::Definition => {
            // A definition claim may extend over the rest of its last line
            // (the line break) and may be split by a container prefix that
            // outranks it, but it never leaves that line.
            let in_span = index.definitions().iter().any(|(_, definition)| {
                range.start < definition.span.end
                    && definition.span.start < range.end
                    && range.end <= line_end_byte(index, definition.span.end)
            });
            assert!(
                in_span,
                "definition marker outside every definition span: {text:?} {block:?}"
            );
        }
    }
}

/// A block whose scanner model implies a marker must actually produce it:
/// the counterpart of the over-hiding checks (under-hiding).
fn assert_implied_markers(index: &BlockIndex, block_index: usize, pieces: &[DecorationPiece]) {
    let block = &index.blocks()[block_index];
    let range = block_range(index, block_index);
    let roles: Vec<BlockMarkerRole> = hidden_blocks(pieces)
        .into_iter()
        .map(|(_, role)| role)
        .collect();
    match block.leaf {
        BlockKind::AtxHeading(_) => assert!(
            roles.contains(&BlockMarkerRole::HeadingHash),
            "ATX heading without a hash claim: {block:?}"
        ),
        BlockKind::SetextHeading(_) => assert!(
            roles.contains(&BlockMarkerRole::SetextUnderline),
            "setext heading without an underline claim: {block:?}"
        ),
        BlockKind::FencedCode => assert!(
            roles.contains(&BlockMarkerRole::CodeFence),
            "fenced code without a fence claim: {block:?}"
        ),
        BlockKind::Table => assert!(
            roles.contains(&BlockMarkerRole::TableDelimiter),
            "table without a delimiter claim: {block:?}"
        ),
        BlockKind::ThematicBreak => assert!(
            roles.contains(&BlockMarkerRole::ThematicBreak),
            "thematic break without a rule claim: {block:?}"
        ),
        // The scanner may classify a line that pulldown treats as plain text.
        // Check hiding only for a confirmed definition.
        BlockKind::ReferenceDefinition
            if index
                .definitions()
                .spans()
                .iter()
                .any(|span| span.start < range.end && range.start < span.end) =>
        {
            assert!(
                roles.contains(&BlockMarkerRole::Definition),
                "definition block without a definition claim: {block:?}"
            );
        }
        _ => {}
    }
    if block
        .container_path()
        .iter()
        .any(|container| container.kind == ContainerKind::BlockQuote)
    {
        assert!(
            roles.contains(&BlockMarkerRole::QuoteMarker),
            "quote container without a quote marker: {block:?}"
        );
    }
}

/// A block marker on the caret's line flips to marker text of the same range.
fn assert_reveal_ranges(
    index: &BlockIndex,
    block_index: usize,
    outside: &[DecorationPiece],
    caret: usize,
) {
    let caret_line = line_of(index, caret);
    let revealed = decorate_block(index, block_index, Reveal { caret: Some(caret) });
    let texts = marker_texts(&revealed);
    for (range, role) in hidden_blocks(outside) {
        if role == BlockMarkerRole::Definition || line_of(index, range.start) != caret_line {
            continue;
        }
        assert!(
            texts.contains(&range),
            "marker {role:?} {range:?} did not flip to marker text: {revealed:?}"
        );
    }
}

/// One block's decoration invariants at one caret.
fn check_block_at(index: &BlockIndex, source: &str, block_index: usize, caret: Option<usize>) {
    let block_range = block_range(index, block_index);
    let pieces = decorate_block(index, block_index, Reveal { caret });
    assert_tiling(source, &block_range, &pieces);

    let caret_line = caret.map(|caret| line_of(index, caret));
    for (range, role) in hidden_blocks(&pieces) {
        assert_role(source, index, block_index, &range, role);
        if role != BlockMarkerRole::Definition {
            assert!(
                caret_line != Some(line_of(index, range.start)),
                "block marker {role:?} {range:?} stayed hidden on the caret's line"
            );
        }
    }
}

/// Check one block at a deterministic caret sample.
fn check_block(index: &BlockIndex, source: &str, block_index: usize, rng: &mut SplitMix64) {
    let block_range = block_range(index, block_index);
    let len = block_range.end - block_range.start;
    let mut carets = vec![
        None,
        Some(block_range.start),
        Some(block_range.end),
        Some(block_range.start + rng.below(len.max(1))),
    ];
    // One caret per line start, so every line's reveal is exercised.
    for line in source[block_range.clone()]
        .match_indices('\n')
        .map(|(offset, _)| block_range.start + offset + 1)
    {
        carets.push(Some(line));
    }
    let outside_pieces = decorate_block(index, block_index, Reveal::NONE);
    assert_implied_markers(index, block_index, &outside_pieces);
    for &caret in &carets {
        check_block_at(index, source, block_index, caret);
        if let Some(caret) = caret {
            assert_reveal_ranges(index, block_index, &outside_pieces, caret);
        }
    }

    // A marker byte away from the caret's line stays hidden.
    let outside = hidden_blocks(&outside_pieces);
    if let Some(caret) = carets.iter().flatten().next().copied() {
        let caret_line = line_of(index, caret);
        let inside = decorate_block(index, block_index, Reveal { caret: Some(caret) });
        let inside_hidden: Vec<Range<usize>> = hidden_blocks(&inside)
            .into_iter()
            .map(|(range, _)| range)
            .collect();
        for (range, role) in outside {
            if role != BlockMarkerRole::Definition && line_of(index, range.start) != caret_line {
                assert!(
                    inside_hidden.contains(&range),
                    "marker {role:?} {range:?} vanished from another line's caret"
                );
            }
        }
    }
}

/// A document with one block of every [`BlockKind`].
const EVERY_KIND: &str = concat!(
    "# heading\n",
    "\n",
    "setext title\n",
    "===\n",
    "\n",
    "paragraph with *em* and **strong**\n",
    "\n",
    "- bullet\n",
    "\n",
    "1. ordered\n",
    "\n",
    "- [ ] task\n",
    "\n",
    "> quoted *em*\n",
    "> second line\n",
    "\n",
    "| a | b |\n",
    "|---|---|\n",
    "| 1 | 2 |\n",
    "\n",
    "```rust\n",
    "code not *em*\n",
    "```\n",
    "\n",
    "    indented code\n",
    "\n",
    "---\n",
    "\n",
    "<div>html</div>\n",
    "\n",
    "[ref]: /url \"title\"\n",
);

#[test]
fn every_block_kind_tiles_with_valid_roles() {
    let index = BlockIndex::new(EVERY_KIND);
    let source = source_of(&index);
    let mut rng = SplitMix64::new(0xB10C_0009);
    let mut kinds: Vec<BlockKind> = index.blocks().iter().map(|block| block.kind).collect();
    kinds.sort_by_key(|kind| format!("{kind:?}"));
    kinds.dedup();
    assert_eq!(kinds.len(), 13, "not every block kind: {kinds:?}");
    let leaves: Vec<BlockKind> = index.blocks().iter().map(|block| block.leaf).collect();
    assert!(leaves.contains(&BlockKind::IndentedCode));
    assert!(leaves.contains(&BlockKind::HtmlBlock));
    assert!(leaves.contains(&BlockKind::ReferenceDefinition));
    for block_index in 0..index.blocks().len() {
        check_block(&index, &source, block_index, &mut rng);
    }
}

#[test]
fn heading_hashes_reveal_only_on_their_line() {
    let index = BlockIndex::new("# one\n\n# two\n");
    let first = decorate_block(&index, 0, Reveal::NONE);
    assert_eq!(
        hidden_blocks(&first),
        vec![(0..2, BlockMarkerRole::HeadingHash)]
    );

    // Caret in the first heading reveals it...
    let revealed = decorate_block(&index, 0, Reveal::caret(0));
    assert!(hidden_blocks(&revealed).is_empty());
    assert!(marker_texts(&revealed).contains(&(0..2)));

    // ...but a caret in the second heading leaves the first hidden.
    let elsewhere = decorate_block(&index, 0, Reveal::caret(8));
    assert_eq!(
        hidden_blocks(&elsewhere),
        vec![(0..2, BlockMarkerRole::HeadingHash)]
    );

    // Closing hashes are a separate marker and flip with the same line.
    let closed = BlockIndex::new("# title ###\n");
    let pieces = decorate_block(&closed, 0, Reveal::NONE);
    let roles = hidden_blocks(&pieces);
    assert!(roles.iter().any(|(range, _)| *range == (0..2)));
    assert!(
        roles.iter().any(|(range, _)| *range == (7..11)),
        "{roles:?}"
    );
}

#[test]
fn list_markers_reveal_only_in_their_item() {
    let index = BlockIndex::new("- one\n- two\n");
    let first = decorate_block(&index, 0, Reveal::NONE);
    let second = decorate_block(&index, 1, Reveal::NONE);
    assert_eq!(
        hidden_blocks(&first),
        vec![(0..2, BlockMarkerRole::ListMarker)]
    );
    assert_eq!(
        hidden_blocks(&second),
        vec![(6..8, BlockMarkerRole::ListMarker)]
    );

    // Caret in the second item: only the second bullet is revealed.
    let revealed = decorate_block(&index, 1, Reveal::caret(6));
    assert!(hidden_blocks(&revealed).is_empty());
    assert!(marker_texts(&revealed).contains(&(6..8)));
    let other = decorate_block(&index, 0, Reveal::caret(6));
    assert_eq!(
        hidden_blocks(&other),
        vec![(0..2, BlockMarkerRole::ListMarker)]
    );
}

#[test]
fn quote_markers_reveal_line_by_line() {
    let source = "> one\n> two\n> three\n";
    let index = BlockIndex::new(source);
    assert_eq!(index.blocks().len(), 1);
    let none = decorate_block(&index, 0, Reveal::NONE);
    assert_eq!(
        hidden_blocks(&none),
        vec![
            (0..2, BlockMarkerRole::QuoteMarker),
            (6..8, BlockMarkerRole::QuoteMarker),
            (12..14, BlockMarkerRole::QuoteMarker),
        ]
    );

    // Caret on line 0: only the first marker reveals.
    let first = decorate_block(&index, 0, Reveal::caret(0));
    assert_eq!(
        hidden_blocks(&first),
        vec![
            (6..8, BlockMarkerRole::QuoteMarker),
            (12..14, BlockMarkerRole::QuoteMarker),
        ]
    );

    // Caret on line 1: only the second.
    let second = decorate_block(&index, 0, Reveal::caret(6));
    assert_eq!(
        hidden_blocks(&second),
        vec![
            (0..2, BlockMarkerRole::QuoteMarker),
            (12..14, BlockMarkerRole::QuoteMarker),
        ]
    );

    // The newline byte belongs to the line it ends; the byte after it is the
    // next line.
    assert_eq!(
        hidden_blocks(&decorate_block(&index, 0, Reveal::caret(5))),
        hidden_blocks(&first)
    );
    assert_eq!(
        hidden_blocks(&decorate_block(&index, 0, Reveal::caret(6))),
        hidden_blocks(&second)
    );

    // Nested quotes reveal by line too.
    let nested = BlockIndex::new("> > a\n> > b\n");
    let pieces = decorate_block(&nested, 0, Reveal::NONE);
    assert_eq!(
        hidden_blocks(&pieces),
        vec![
            (0..2, BlockMarkerRole::QuoteMarker),
            (2..4, BlockMarkerRole::QuoteMarker),
            (6..8, BlockMarkerRole::QuoteMarker),
            (8..10, BlockMarkerRole::QuoteMarker),
        ]
    );
    let revealed = decorate_block(&nested, 0, Reveal::caret(7));
    let remaining = hidden_blocks(&revealed);
    assert_eq!(
        remaining,
        vec![
            (0..2, BlockMarkerRole::QuoteMarker),
            (2..4, BlockMarkerRole::QuoteMarker),
        ]
    );
    assert!(marker_texts(&revealed).contains(&(6..8)));
    assert!(marker_texts(&revealed).contains(&(8..10)));
}

/// The overlay owns the `> ` on a continuation line: an inline construct whose
/// range spans it (an emphasis across quote lines) must not reveal it from a
/// caret on another line.
#[test]
fn inline_reveal_does_not_reveal_continuation_quote_markers() {
    let source = "> a *b\n> c* d\n";
    let index = BlockIndex::new(source);
    let parse = kern_core::parse_inline_tree(&index, 0);
    let emphasis = parse
        .nodes
        .iter()
        .find(|node| node.kind == kern_core::InlineKind::Emphasis)
        .expect("emphasis");
    // The emphasis range spans the continuation quote marker.
    assert!(emphasis.range.start < 7 && 9 < emphasis.range.end);

    // Caret inside the emphasis, on the first line: the second line's quote
    // marker stays hidden.
    let pieces = decorate_block(&index, 0, Reveal::caret(5));
    assert!(
        hidden_blocks(&pieces).contains(&(7..9, BlockMarkerRole::QuoteMarker)),
        "{pieces:?}"
    );
    // Caret on the second line reveals it.
    let pieces = decorate_block(&index, 0, Reveal::caret(13));
    assert!(marker_texts(&pieces).contains(&(7..9)));
}

#[test]
fn task_boxes_are_block_markers_with_their_state() {
    let index = BlockIndex::new("- [ ] todo\n- [x] done\n- [X] shout\n");
    let unchecked = decorate_block(&index, 0, Reveal::NONE);
    assert_eq!(
        hidden_blocks(&unchecked),
        vec![
            (0..2, BlockMarkerRole::ListMarker),
            (2..6, BlockMarkerRole::TaskBox { checked: false }),
        ]
    );
    let checked = decorate_block(&index, 1, Reveal::NONE);
    assert_eq!(
        hidden_blocks(&checked),
        vec![
            (11..13, BlockMarkerRole::ListMarker),
            (13..17, BlockMarkerRole::TaskBox { checked: true }),
        ]
    );
    let shout = decorate_block(&index, 2, Reveal::NONE);
    assert_eq!(
        hidden_blocks(&shout),
        vec![
            (22..24, BlockMarkerRole::ListMarker),
            (24..28, BlockMarkerRole::TaskBox { checked: true }),
        ]
    );
    // Reveal flips the box (and the bullet) on the caret's line.
    let revealed = decorate_block(&index, 1, Reveal::caret(13));
    assert!(hidden_blocks(&revealed).is_empty());
    assert!(marker_texts(&revealed).contains(&(13..17)));

    // Ordered task items are task items too (GFM), with the same state.
    let ordered = BlockIndex::new("1. [ ] todo\n2. [x] done\n");
    assert_eq!(ordered.blocks()[0].kind, BlockKind::TaskList);
    assert_eq!(
        hidden_blocks(&decorate_block(&ordered, 0, Reveal::NONE)),
        vec![
            (0..3, BlockMarkerRole::ListMarker),
            (3..7, BlockMarkerRole::TaskBox { checked: false }),
        ]
    );
    assert_eq!(
        hidden_blocks(&decorate_block(&ordered, 1, Reveal::NONE)),
        vec![
            (12..15, BlockMarkerRole::ListMarker),
            (15..19, BlockMarkerRole::TaskBox { checked: true }),
        ]
    );
}

#[test]
fn table_delimiter_is_hidden_and_cell_pipes_are_styled() {
    let index = BlockIndex::new("| a | b |\n|---|:-:|\n| 1 | 2 |\n");
    let pieces = decorate_block(&index, 0, Reveal::NONE);
    let empty_caret = hidden_blocks(&pieces);
    assert_eq!(empty_caret, vec![(10..20, BlockMarkerRole::TableDelimiter)]);
    // Header and body pipes are styled marker text, the code-span pipe is not.
    let markers = marker_texts(&pieces);
    assert!(markers.contains(&(0..1)));
    assert!(markers.contains(&(8..9)));
    assert!(markers.contains(&(24..25)));

    let code = BlockIndex::new("| a |\n|---|\n| `x|y` |\n");
    let pieces = marker_pipes(&code);
    assert!(
        !pieces.contains(&(16..17)),
        "pipe inside a code span must stay code: {pieces:?}"
    );

    // Caret on the delimiter line reveals the delimiter row as marker text.
    let revealed = decorate_block(&index, 0, Reveal::caret(10));
    assert!(hidden_blocks(&revealed).is_empty());
    assert!(marker_texts(&revealed).contains(&(10..20)));
}

/// Ranges of `|` bytes emitted as `MARKER` text.
fn marker_pipes(index: &BlockIndex) -> Vec<Range<usize>> {
    marker_texts(&decorate_block(index, 0, Reveal::NONE))
}

#[test]
fn code_fences_reveal_only_on_their_line() {
    let source = "```rust\ncode\n```\n";
    let index = BlockIndex::new(source);
    let none = decorate_block(&index, 0, Reveal::NONE);
    assert_eq!(
        hidden_blocks(&none),
        vec![
            (0..8, BlockMarkerRole::CodeFence),
            (13..17, BlockMarkerRole::CodeFence),
        ]
    );
    // Caret in the code content reveals no fence.
    let content = decorate_block(&index, 0, Reveal::caret(9));
    assert_eq!(hidden_blocks(&content), hidden_blocks(&none));
    // Caret on the opening line reveals only the opening.
    let opening = decorate_block(&index, 0, Reveal::caret(0));
    assert_eq!(
        hidden_blocks(&opening),
        vec![(13..17, BlockMarkerRole::CodeFence)]
    );
    assert!(marker_texts(&opening).contains(&(0..8)));
    // Caret on the closing line reveals only the closing.
    let closing = decorate_block(&index, 0, Reveal::caret(13));
    assert_eq!(
        hidden_blocks(&closing),
        vec![(0..8, BlockMarkerRole::CodeFence)]
    );
    assert!(marker_texts(&closing).contains(&(13..17)));
}

#[test]
fn reference_definitions_are_never_revealed() {
    let source = "[a]: /u \"t\"\n\npara\n";
    let index = BlockIndex::new(source);
    let block = block_range(&index, 0);
    for caret in [
        None,
        Some(block.start),
        Some(block.start + 3),
        Some(block.end - 1),
    ] {
        let pieces = decorate_block(&index, 0, Reveal { caret });
        assert_tiling(source, &block, &pieces);
        assert!(
            pieces.iter().all(|piece| matches!(
                piece.kind,
                PieceKind::HiddenBlock {
                    role: BlockMarkerRole::Definition
                }
            )),
            "caret {caret:?} revealed a definition: {pieces:?}"
        );
    }

    // A definition inside a quote: the continuation line's quote prefix is
    // container syntax, not definition syntax, so it reveals on its line -
    // while every definition byte stays hidden.
    let nested = "> [q]:\n> /u \"t\"\n";
    let index = BlockIndex::new(nested);
    let definition = index
        .definitions()
        .get("q")
        .expect("definition")
        .span
        .clone();
    for caret in [
        None,
        Some(0),
        Some(7),
        Some(definition.start),
        Some(definition.end - 1),
    ] {
        let pieces = decorate_block(&index, 0, Reveal { caret });
        assert_tiling(nested, &block_range(&index, 0), &pieces);
        for piece in &pieces {
            if piece.range.start >= definition.start && piece.range.end <= definition.end {
                match piece.kind {
                    PieceKind::HiddenBlock {
                        role: BlockMarkerRole::Definition,
                    } => {}
                    // A container prefix owns its own bytes at every caret.
                    PieceKind::HiddenBlock {
                        role: BlockMarkerRole::QuoteMarker,
                    } => assert_eq!(piece.range, 7..9),
                    PieceKind::Text { styles } => {
                        assert!(styles.contains(kern_core::StyleSet::MARKER));
                        assert_eq!(
                            piece.range,
                            7..9,
                            "caret {caret:?} revealed a definition byte"
                        );
                    }
                    ref other => panic!("caret {caret:?}: definition byte became {other:?}"),
                }
            }
        }
    }
    let revealed = decorate_block(&index, 0, Reveal::caret(7));
    assert!(marker_texts(&revealed).contains(&(7..9)));
}

#[test]
fn out_of_range_and_empty_blocks_decorate_to_nothing() {
    let index = BlockIndex::new("para\n");
    assert!(decorate_block(&index, 99, Reveal::NONE).is_empty());
    let empty = BlockIndex::new("");
    assert!(empty.blocks().is_empty());
    assert!(decorate_block(&empty, 0, Reveal::NONE).is_empty());
}

#[test]
fn crlf_and_multibyte_blocks_tile() {
    let source = "# é中🙂\r\n\r\n> quote *é*\r\n> more\r\n\r\n- [x] 中\r\n";
    let index = BlockIndex::new(source);
    let mut rng = SplitMix64::new(0x0C12_F009);
    for block_index in 0..index.blocks().len() {
        check_block(&index, source, block_index, &mut rng);
    }
}

/// Snippets with a mix of block kinds and nesting.
fn generate_document(rng: &mut SplitMix64) -> String {
    const INLINE: &[&str] = &[
        "plain text",
        "*em* and **strong**",
        "`code` and [link](u)",
        "![alt](img.png)",
        "~~gone~~ and <https://x>",
        "text with \\* escape",
        "é中🙂",
    ];
    let inline = |rng: &mut SplitMix64| INLINE[rng.below(INLINE.len())];
    let mut doc = String::new();
    for _ in 0..1 + rng.below(6) {
        match rng.below(19) {
            0 => doc.push_str(&format!("# heading {}\n\n", inline(rng))),
            1 => doc.push_str(&format!("setext {}\n===\n\n", inline(rng))),
            2 => doc.push_str(&format!(
                "para {}\nsecond line {}\n\n",
                inline(rng),
                inline(rng)
            )),
            3 => doc.push_str("```rust\ncode *not em*\n# not heading\n```\n\n"),
            4 => doc.push_str("    indented code\n    more\n\n"),
            5 => doc.push_str(&format!("- item {}\n- second\n\n", inline(rng))),
            6 => doc.push_str("1. first\n2. second\n\n"),
            7 => doc.push_str(&format!("- [ ] todo {}\n- [x] done\n\n", inline(rng))),
            8 => doc.push_str(&format!(
                "> quoted {}\n> second {}\n\n",
                inline(rng),
                inline(rng)
            )),
            9 => doc.push_str(&format!("> > nested {}\n> > more\n\n", inline(rng))),
            10 => doc.push_str("| a | b |\n|---|:-:|\n| 1 | 2 |\n\n"),
            11 => doc.push_str(&format!(
                "| {} | b |\n|---|---|\n| `x|y` | z |\n\n",
                inline(rng)
            )),
            12 => doc.push_str("---\n\n"),
            13 => doc.push_str("<div>html</div>\n\n"),
            14 => doc.push_str(&format!(
                "[{}]: /url \"title\"\n\n",
                ["ref", "a b", "Σ"][rng.below(3)]
            )),
            15 => doc.push_str("> - item in quote\n>   continuation *em*\n\n"),
            16 => doc.push_str(&format!("> # heading in quote {}\n\n", inline(rng))),
            17 => doc.push_str("> [q]: /url \"t\"\n> more text\n\n"),
            _ => doc.push_str(&format!("{}\n{}\n\n", inline(rng), inline(rng))),
        }
    }
    // Mix in CRLF for some documents.
    if rng.below(4) == 0 {
        doc = doc.replace('\n', "\r\n");
    }
    doc
}

#[test]
fn seeded_generated_documents_tile_and_hide_only_markers() {
    let mut rng = SplitMix64::new(0x5EED_B10C);
    let mut blocks = 0usize;
    let mut hidden_block_pieces = 0usize;
    let mut roles: Vec<BlockMarkerRole> = Vec::new();
    for _ in 0..300 {
        let doc = generate_document(&mut rng);
        let index = BlockIndex::new(&doc);
        for block_index in 0..index.blocks().len() {
            check_block(&index, &doc, block_index, &mut rng);
            let pieces = decorate_block(&index, block_index, Reveal::NONE);
            let markers = hidden_blocks(&pieces);
            hidden_block_pieces += markers.len();
            roles.extend(markers.into_iter().map(|(_, role)| role));
            blocks += 1;
        }
    }
    assert!(
        blocks > 1000,
        "generator produced too few blocks ({blocks})"
    );
    assert!(
        hidden_block_pieces > 500,
        "generator produced too few block markers ({hidden_block_pieces})"
    );
    // TaskBox appears with both checked states; table pipes are styled text,
    // not a hidden role.
    roles.sort_by_key(|role| format!("{role:?}"));
    roles.dedup();
    assert_eq!(
        roles.len(),
        10,
        "generated corpus does not exercise every hidden role: {roles:?}"
    );
}

/// The real benchmark fixture, sampled (the full sweep belongs to the inline
/// suite; this checks that real-world blocks tile under v2).
#[test]
fn fixture_blocks_tile_under_block_decoration() {
    let fixture = std::fs::read_to_string(fixture_path()).expect("read fixture");
    let index = BlockIndex::new(&fixture);
    let mut rng = SplitMix64::new(0xF1C7_0009);
    let mut checked = 0usize;
    for block_index in (0..index.blocks().len()).step_by(97) {
        check_block(&index, &fixture, block_index, &mut rng);
        checked += 1;
    }
    assert!(checked > 200, "too few fixture blocks checked ({checked})");
}

/// Reference definitions are exactly the hidden definition bytes: the
/// decoration's `Definition` markers cover every definition span that is in a
/// block, and nothing outside them (except a definition block's line break).
#[test]
fn definition_hiding_matches_the_definition_map() {
    let doc = "[a]: /u\n\n> [q]:\n> /url \"t\"\n\n- [b]: /b\n\npara [a] [q]\n";
    let index = BlockIndex::new(doc);
    let definitions = DefinitionMap::from_index(&index);
    let source = source_of(&index);
    let mut covered: Vec<Range<usize>> = Vec::new();
    for block_index in 0..index.blocks().len() {
        let pieces = decorate_block(&index, block_index, Reveal::NONE);
        for (range, role) in hidden_blocks(&pieces) {
            if role == BlockMarkerRole::Definition {
                covered.push(range);
            }
        }
    }
    for (_, definition) in definitions.iter() {
        assert!(
            covered.iter().any(|range| {
                definition.span.start <= range.start && range.end <= definition.span.end
                    || (range.start <= definition.span.start && definition.span.end <= range.end)
            }),
            "definition span {:?} ({:?}) not covered: {covered:?}",
            definition.span,
            &source[definition.span.clone()]
        );
    }
}

/// `Event`-level cross-check: a `HiddenBlock` never covers a pulldown text
/// event. Block markers are stripped by the block parser, so they cannot be
/// text; this catches a prefix matcher that eats content.
#[test]
fn hidden_block_never_covers_pulldown_text() {
    const GFM: Options = Options::ENABLE_TABLES
        .union(Options::ENABLE_STRIKETHROUGH)
        .union(Options::ENABLE_TASKLISTS);
    let mut rng = SplitMix64::new(0xC0DE_B10C);
    for _ in 0..100 {
        let doc = generate_document(&mut rng);
        let index = BlockIndex::new(&doc);
        let mut mask = vec![false; doc.len()];
        for (event, range) in Parser::new_ext(&doc, GFM).into_offset_iter() {
            if matches!(
                event,
                Event::Text(_) | Event::Code(_) | Event::InlineHtml(_)
            ) {
                for byte in range {
                    mask[byte] = true;
                }
            }
        }
        for block_index in 0..index.blocks().len() {
            let pieces = decorate_block(&index, block_index, Reveal::NONE);
            for (range, role) in hidden_blocks(&pieces) {
                // Container prefixes can sit inside a contiguous inline event
                // range: a code span crossing a continuation line has the
                // `> ` inside its pulldown `Code` range, although the payload
                // excludes it (the marker is block syntax). The oracle
                // therefore applies to non-container roles only; the
                // ownership of the prefix is pinned by
                // `code_span_across_a_quote_marker_keeps_the_marker_out_of_the_payload`.
                if matches!(
                    role,
                    BlockMarkerRole::QuoteMarker | BlockMarkerRole::ListMarker
                ) {
                    continue;
                }
                for byte in range {
                    assert!(
                        !mask[byte],
                        "hidden block marker {role:?} covers pulldown text at byte {byte} ({:?})",
                        doc.get(byte..).and_then(|rest| rest.chars().next())
                    );
                }
            }
        }
    }
}

/// Shapes where block syntax and inline constructs meet: a multi-line image
/// widget spanning a quote marker, empty markers, tabs, CRLF, escapes and a
/// final line without a newline. Every block at every caret must tile and keep
/// the role grammar.
#[test]
fn edge_shapes_tile_with_valid_roles() {
    let documents = [
        "> ![a\n> b](u)\n",
        "> > > deep\n",
        "- [ ]\n",
        "- [x]\n",
        "| a \\| b |\n|---|---|\n",
        "> ```\n> code\n> ```\n",
        "-\titem\n",
        "#\n",
        "```\n```\n",
        "> ---\n",
        "text\nwithout trailing newline",
        "\r\n\r\n# h\r\n\r\n> q\r\n",
        "> - [x] task\n",
        "> a *b\n> c* d\n",
        "> quote\nlazy continuation *em*\n",
        "- item\n  ```\n  code\n  ```\n",
        "> -\n>  /u \"t\"\n",
        "10) \n[a]: /u\n  text *em\n    ### h ###\n",
        "[a]: /u\n\n[a]\n",
    ];
    for doc in documents {
        let index = BlockIndex::new(doc);
        for block_index in 0..index.blocks().len() {
            let range = block_range(&index, block_index);
            let mut carets = vec![None, Some(range.start), Some(range.end)];
            for (offset, _) in doc[range.clone()].char_indices() {
                carets.push(Some(range.start + offset));
            }
            for caret in carets {
                check_block_at(&index, doc, block_index, caret);
            }
        }
    }
}

/// Indented leaf markers (1-3 spaces, as the block scanner allows) are
/// claimed; the indentation itself stays text.
#[test]
fn indented_leaf_markers_are_claimed() {
    type ExpectedMarker = (Range<usize>, BlockMarkerRole);
    type Case<'a> = (&'a str, &'a [ExpectedMarker]);
    let cases: &[Case<'_>] = &[
        (" # h\n", &[(1..3, BlockMarkerRole::HeadingHash)]),
        ("   # h\n", &[(3..5, BlockMarkerRole::HeadingHash)]),
        (
            ">    # h\n",
            &[
                (0..2, BlockMarkerRole::QuoteMarker),
                (5..7, BlockMarkerRole::HeadingHash),
            ],
        ),
        (
            "title\n  ===\n",
            &[(8..12, BlockMarkerRole::SetextUnderline)],
        ),
    ];
    for (doc, expected) in cases {
        let index = BlockIndex::new(doc);
        let pieces = decorate_block(&index, 0, Reveal::NONE);
        assert_eq!(&hidden_blocks(&pieces), expected, "{doc:?}");
    }
    // A fence keeps both fences even when the opening line is indented.
    let index = BlockIndex::new("  ```\ncode\n  ```\n");
    let roles = hidden_blocks(&decorate_block(&index, 0, Reveal::NONE));
    assert_eq!(roles.len(), 2, "{roles:?}");
    assert!(roles
        .iter()
        .all(|(_, role)| *role == BlockMarkerRole::CodeFence));
    assert_eq!(roles[0].0, 2..6);
    assert_eq!(roles[1].0, 13..17);
    // And inside a quote.
    let index = BlockIndex::new(">  ```\n> code\n>  ```\n");
    let roles = hidden_blocks(&decorate_block(&index, 0, Reveal::NONE));
    assert_eq!(
        roles
            .iter()
            .filter(|(_, role)| *role == BlockMarkerRole::CodeFence)
            .count(),
        2,
        "{roles:?}"
    );
}

/// A leading tab reaches column four. A second tab in a quote or
/// list can also put apparent syntax inside indented code.
#[test]
fn tab_indented_lines_are_not_over_hidden() {
    for doc in [
        "\t# h\n",
        "  \t# h\n",
        "> \t\t# h\n",
        "-\t\t# h\n",
        "\t[a]: /u\n",
        "\t~~~\n",
    ] {
        let index = BlockIndex::new(doc);
        assert_eq!(index.blocks()[0].leaf, BlockKind::IndentedCode, "{doc:?}");
        for block_index in 0..index.blocks().len() {
            let pieces = decorate_block(&index, block_index, Reveal::NONE);
            assert!(
                !hidden_blocks(&pieces).iter().any(|(_, role)| matches!(
                    role,
                    BlockMarkerRole::HeadingHash
                        | BlockMarkerRole::Definition
                        | BlockMarkerRole::CodeFence
                )),
                "{doc:?} claimed a marker behind a tab: {pieces:?}"
            );
            assert_tiling(doc, &block_range(&index, block_index), &pieces);
        }
    }
}

#[test]
fn tabs_within_three_columns_of_a_container_allow_leaf_syntax() {
    for doc in [
        "> \t# h\n",
        ">\t# h\n",
        "-\t# h\n",
        "> -\t# h\n",
        "- item\n\n\t# h\n",
    ] {
        let index = BlockIndex::new(doc);
        let n = index.blocks().len() - 1;
        assert_eq!(index.blocks()[n].leaf, BlockKind::AtxHeading(1), "{doc:?}");
        let pieces = decorate_block(&index, n, Reveal::NONE);
        let hash = doc.find('#').unwrap();
        assert!(
            hidden_blocks(&pieces).contains(&(hash..hash + 2, BlockMarkerRole::HeadingHash)),
            "{doc:?}: {pieces:?}"
        );
        assert_tiling(doc, &block_range(&index, n), &pieces);
    }
    for doc in ["> \t~~~rust\n> x\n> \t~~~\n", "-\t~~~rust\n\tcode\n\t~~~\n"] {
        let index = BlockIndex::new(doc);
        assert_eq!(index.blocks().len(), 1, "{doc:?}");
        let pieces = decorate_block(&index, 0, Reveal::NONE);
        assert_eq!(
            hidden_blocks(&pieces)
                .iter()
                .filter(|(_, role)| *role == BlockMarkerRole::CodeFence)
                .count(),
            2,
            "{doc:?}: {pieces:?}"
        );
    }
}

#[test]
fn diagram_fences_share_tab_stops_and_reveal_every_source_line() {
    for prefix in [">\t", "> \t", "-\t"] {
        let next = if prefix == "-\t" { "\t" } else { prefix };
        let doc = format!(
            "한글\n\n{prefix}~~~mermaid\r\n{next}graph TD\r\n{next}\tA --> B\r\n{next}~~~\r\n\nend"
        );
        let index = BlockIndex::new(&doc);
        let widget = |caret| {
            decorate_block(&index, 1, caret).iter().any(|piece| {
                matches!(&piece.kind, PieceKind::Widget { widget, .. } if matches!(widget.as_ref(), WidgetKind::Mermaid { .. }))
            })
        };
        assert!(widget(Reveal::NONE), "{doc:?}");
        let buffer = index.text_buffer();
        for line in 0..buffer.len_lines() {
            let offset = buffer.char_to_byte(buffer.line_to_char(line).unwrap());
            assert_eq!(
                widget(Reveal::caret(offset)),
                !(2..6).contains(&line),
                "{doc:?} {line}"
            );
        }
    }
}

/// The `[TODO]` repro and friends: lines the block scanner once called
/// definitions but pulldown renders as prose stay visible.
#[test]
fn definition_like_prose_stays_visible() {
    for doc in [
        "[TODO]: fix this later\n",
        "[a]: /u \"t\" extra\n",
        "[a]: /u [b]: /v\n",
        "[a]: /u \"title\n# heading\nend\"\n",
        "\t[a]: /u\n",
    ] {
        let index = BlockIndex::new(doc);
        for block_index in 0..index.blocks().len() {
            let pieces = decorate_block(&index, block_index, Reveal::NONE);
            assert!(
                !hidden_blocks(&pieces)
                    .iter()
                    .any(|(_, role)| *role == BlockMarkerRole::Definition),
                "{doc:?} block {block_index} hid a non-definition: {pieces:?}"
            );
        }
    }
    // The exact repro is one fully visible paragraph.
    let index = BlockIndex::new("[TODO]: fix this later\n");
    assert_eq!(index.blocks()[0].kind, BlockKind::Paragraph);
    let pieces = decorate_block(&index, 0, Reveal::NONE);
    assert!(pieces
        .iter()
        .all(|piece| matches!(piece.kind, PieceKind::Text { .. })));
    // A real definition is still hidden.
    let index = BlockIndex::new("[a]: /u \"t\"\n");
    assert!(!hidden_blocks(&decorate_block(&index, 0, Reveal::NONE)).is_empty());
}

/// A code span that crosses a quote continuation line: the `> ` is block
/// syntax (hidden as a quote marker) and the displayed code payload is the
/// CommonMark text without it.
#[test]
fn code_span_across_a_quote_marker_keeps_the_marker_out_of_the_payload() {
    let doc = "> `a\n> b`\n";
    let index = BlockIndex::new(doc);
    let pieces = decorate_block(&index, 0, Reveal::NONE);
    assert!(
        hidden_blocks(&pieces).contains(&(5..7, BlockMarkerRole::QuoteMarker)),
        "{pieces:?}"
    );
    let payload: String = pieces
        .iter()
        .filter_map(|piece| match piece.kind {
            PieceKind::Text { styles } if styles.contains(kern_core::StyleSet::CODE) => {
                Some(&doc[piece.range.clone()])
            }
            _ => None,
        })
        .collect();
    assert_eq!(payload, "a\nb");
}

/// Caret affinity on CRLF line breaks: `\r` and `\n` belong to the line they
/// end; the first byte after `\n` belongs to the next line.
#[test]
fn caret_at_line_ends_has_line_affinity() {
    let doc = "> a\r\n> b\r\n";
    let index = BlockIndex::new(doc);
    let hidden = |caret: usize| hidden_blocks(&decorate_block(&index, 0, Reveal::caret(caret)));
    for caret in [2, 3, 4] {
        assert_eq!(
            hidden(caret),
            vec![(5..7, BlockMarkerRole::QuoteMarker)],
            "caret {caret}"
        );
    }
    assert_eq!(
        hidden(5),
        vec![(0..2, BlockMarkerRole::QuoteMarker)],
        "caret 5 starts line 1"
    );
}

/// The claim merge is one sweep, not a per-claim re-sort: 1000 rows must cost
/// about ten times 100 rows, not a hundred times.
#[test]
fn large_table_claim_merge_scales_linearly() {
    fn decorate_rows(rows: usize) -> u128 {
        let mut doc = String::from("| a | b | c | d |\n|---|---|---|---|\n");
        for row in 0..rows {
            doc.push_str(&format!("| {row} | x | y | z |\n"));
        }
        let index = BlockIndex::new(&doc);
        let _ = index.definitions();
        let mut best = u128::MAX;
        for _ in 0..3 {
            let start = std::time::Instant::now();
            let pieces = decorate_block(&index, 0, Reveal::NONE);
            best = best.min(start.elapsed().as_micros());
            assert!(!pieces.is_empty());
        }
        best.max(1)
    }
    let small = decorate_rows(100);
    let large = decorate_rows(1000);
    let ratio = large as f64 / small as f64;
    assert!(
        ratio < 40.0,
        "1000 rows took {ratio:.1}x 100 rows ({small}us -> {large}us): not linear"
    );
}

/// The per-block definition scan is a binary search over sorted spans, not a
/// walk over every earlier definition: 2000 definitions / 4000 blocks must
/// stay in the low milliseconds, where the quadratic version took seconds.
#[test]
fn definition_scan_does_not_scale_quadratically() {
    let mut doc = String::new();
    for i in 0..2000 {
        doc.push_str(&format!("[label{i}]: /url{i}\n\npara {i} [label{i}]\n\n"));
    }
    let index = BlockIndex::new(&doc);
    let _ = index.definitions();
    assert!(index.blocks().len() >= 4000);
    let start = std::time::Instant::now();
    let mut pieces = 0usize;
    for block_index in 0..index.blocks().len() {
        pieces += decorate_block(&index, block_index, Reveal::NONE).len();
    }
    let elapsed = start.elapsed();
    assert!(pieces > 0);
    assert!(
        elapsed.as_millis() < 2_000,
        "2000 definitions / {} blocks took {elapsed:?} (quadratic scan)",
        index.blocks().len()
    );
}

/// A Mermaid fence after non-ASCII text still renders as one atomic diagram
/// widget: the widget is derived from the block's own source slice, never
/// from a byte range fed into the char-indexed buffer API.
#[test]
fn mermaid_block_after_multibyte_text_is_a_widget() {
    let doc = "π — non-ASCII paragraph with café\n\n```mermaid\ngraph TD\n  A --> B\n```\n";
    let index = BlockIndex::new(doc);
    assert_eq!(index.blocks().len(), 2);
    let pieces = decorate_block(&index, 1, Reveal::NONE);
    assert_eq!(pieces.len(), 1, "expected one widget piece, got {pieces:?}");
    match &pieces[0].kind {
        PieceKind::Widget { widget, .. } => {
            assert!(
                matches!(widget.as_ref(), WidgetKind::Mermaid { .. }),
                "expected a Mermaid widget, got {widget:?}"
            );
        }
        other => panic!("expected a widget piece, got {other:?}"),
    }
}
