//! Decoration tiling over the benchmark fixture and seeded generated
//! Markdown, with an independent semantic oracle.
//!
//! The decoration contract is a partition: for every block, the pieces must
//! exactly tile the block's byte range (no gap, no overlap, char boundaries
//! only), and removing the hidden pieces must leave exactly the displayed
//! source. Carets are sampled at char boundaries (and at both construct
//! edges), with and without reveal.
//!
//! The semantic oracle compares the decoration against `pulldown-cmark`'s own
//! text events on the whole source (so document-scoped reference resolution
//! agrees): a `Text` byte inside an inline construct must be a byte pulldown
//! says is visible, and a `Hidden` byte must never be one. That direction is
//! what catches marker leaks such as an escaped character inside a link
//! destination - a property tautological tiling checks cannot see.

use std::ops::Range;
use std::path::{Path, PathBuf};

use kern_core::decoration::{DecorationPiece, PieceKind};
use kern_core::rng::SplitMix64;
use kern_core::{
    decorate, decorate_block, decorate_block_cached, decorate_block_with_definitions,
    decorate_block_with_source, parse_inline_tree, parse_inline_tree_in_block, BlockIndex,
    InlineCache, InlineParse, Reveal, StyleSet,
};
use pulldown_cmark::{Event, Options, Parser};

const FIXTURE: &str = "test-fixtures/native-editor-benchmark.md";

/// Same explicit GFM option set the core uses, math included (a Kern
/// extension: the oracle must read `$...$` exactly as the editor does).
const GFM: Options = Options::ENABLE_TABLES
    .union(Options::ENABLE_STRIKETHROUGH)
    .union(Options::ENABLE_TASKLISTS)
    .union(Options::ENABLE_MATH);

fn fixture_path() -> PathBuf {
    let start = Path::new(env!("CARGO_MANIFEST_DIR"));
    start
        .ancestors()
        .find(|dir| dir.join(FIXTURE).is_file())
        .map(|root| root.join(FIXTURE))
        .unwrap_or_else(|| panic!("fixture {FIXTURE} not found above {}", start.display()))
}

/// Absolute byte range of block `block_index`.
fn block_byte_range(index: &BlockIndex, block_index: usize) -> Range<usize> {
    let buffer = index.text_buffer();
    let block = &index.blocks()[block_index];
    let start = buffer.char_to_byte(block.range.start);
    start..start + buffer.slice(block.range.clone()).len()
}

/// Ranges `pulldown-cmark` itself says are visible text: text, breaks, inline
/// HTML, and code-span interiors (its `Code` range includes the backticks,
/// which are syntax).
fn pulldown_visible_ranges(source: &str) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    for (event, range) in Parser::new_ext(source, GFM).into_offset_iter() {
        match event {
            Event::Text(_) | Event::SoftBreak | Event::HardBreak | Event::InlineHtml(_) => {
                ranges.push(range);
            }
            Event::Code(payload) => {
                let text = &source[range.clone()];
                let open = text.bytes().take_while(|&byte| byte == b'`').count();
                let close = text.bytes().rev().take_while(|&byte| byte == b'`').count();
                if open > 0 && close >= open && open + close <= text.len() {
                    let inner = range.start + open..range.end - close;
                    // Pulldown's offsets include padding, its payload does not.
                    // Check the parser result directly for single-line spans.
                    if source[inner.clone()]
                        .strip_prefix(' ')
                        .and_then(|s| s.strip_suffix(' '))
                        == Some(payload.as_ref())
                    {
                        ranges.push(inner.start + 1..inner.end - 1);
                    } else {
                        ranges.push(inner);
                    }
                } else {
                    ranges.push(range);
                }
            }
            // A math event covers its `$` delimiters too: the expression
            // between them is the text, the delimiters are syntax.
            Event::InlineMath(_) | Event::DisplayMath(_) => {
                let text = &source[range.clone()];
                let open = text.bytes().take_while(|&byte| byte == b'$').count();
                let close = text.bytes().rev().take_while(|&byte| byte == b'$').count();
                if open > 0 && close > 0 && open + close <= text.len() {
                    ranges.push((range.start + open)..(range.end - close));
                } else {
                    ranges.push(range);
                }
            }
            _ => {}
        }
    }
    ranges
}

/// Per-byte "pulldown renders text here" mask for the whole source.
fn document_text_mask(source: &str) -> Vec<bool> {
    let mut mask = vec![false; source.len()];
    for range in pulldown_visible_ranges(source) {
        for byte in range {
            mask[byte] = true;
        }
    }
    mask
}

/// Independent semantic check of the no-caret decoration against `mask`.
///
/// Restated in words: inside an inline construct, a byte the decoration shows
/// as `Text` must be text according to pulldown, and a byte it hides must not
/// be. Widget bytes are displayed atoms, not text, so they are exempt.
fn assert_against_pulldown_mask(
    source: &str,
    parse: &InlineParse,
    block_range: &Range<usize>,
    mask: &[bool],
) {
    let pieces = decorate(parse, block_range.clone(), None);
    let mut in_node = vec![false; block_range.end - block_range.start];
    for node in &parse.nodes {
        for byte in node.range.clone() {
            if let Some(slot) = in_node.get_mut(byte - block_range.start) {
                *slot = true;
            }
        }
    }
    for piece in &pieces {
        for byte in piece.range.clone() {
            let local = byte - block_range.start;
            let described = format!(
                "byte {byte} ({:?}) of piece {piece:?} in block {block_range:?}",
                source.get(byte..).and_then(|rest| rest.chars().next())
            );
            match piece.kind {
                PieceKind::MarkdownBreak { .. } => panic!("document break in strict decoration"),
                PieceKind::Text { .. } => {
                    if in_node[local] {
                        assert!(
                            mask[byte],
                            "{described}: shown as text but pulldown emits no text event"
                        );
                    }
                }
                PieceKind::Hidden { .. } | PieceKind::HiddenBlock { .. } => {
                    assert!(!mask[byte], "{described}: hidden but pulldown renders text");
                }
                PieceKind::Widget { .. } => {}
            }
        }
    }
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
            "empty piece: {piece:?}"
        );
        assert!(
            piece.range.end <= block_range.end,
            "piece {piece:?} outside {block_range:?}"
        );
        assert!(
            source.is_char_boundary(piece.range.start) && source.is_char_boundary(piece.range.end),
            "piece {piece:?} splits a char"
        );
        cursor = piece.range.end;
    }
    assert_eq!(
        cursor, block_range.end,
        "tiling stops at {cursor}, expected {:?}: {pieces:?}",
        block_range.end
    );
}

/// Every non-hidden piece is displayed source: concatenating them equals the
/// block source with the hidden pieces removed. Text-only pieces additionally
/// equal the source minus hidden markers and widgets.
fn assert_displayed_text(source: &str, block_range: &Range<usize>, pieces: &[DecorationPiece]) {
    let mut expected = String::new();
    let mut cursor = block_range.start;
    for piece in pieces {
        if matches!(
            piece.kind,
            PieceKind::Hidden { .. } | PieceKind::HiddenBlock { .. }
        ) {
            expected.push_str(&source[cursor..piece.range.start]);
            cursor = piece.range.end;
        }
    }
    expected.push_str(&source[cursor..block_range.end]);

    let displayed: String = pieces
        .iter()
        .filter(|piece| {
            !matches!(
                piece.kind,
                PieceKind::Hidden { .. } | PieceKind::HiddenBlock { .. }
            )
        })
        .map(|piece| &source[piece.range.clone()])
        .collect();
    assert_eq!(
        displayed, expected,
        "displayed pieces do not match the source minus hidden markers"
    );

    let text: String = pieces
        .iter()
        .filter(|piece| matches!(piece.kind, PieceKind::Text { .. }))
        .map(|piece| &source[piece.range.clone()])
        .collect();
    let mut expected_text = String::new();
    let mut cursor = block_range.start;
    for piece in pieces
        .iter()
        .filter(|piece| !matches!(piece.kind, PieceKind::Text { .. }))
    {
        expected_text.push_str(&source[cursor..piece.range.start]);
        cursor = piece.range.end;
    }
    expected_text.push_str(&source[cursor..block_range.end]);
    assert_eq!(
        text, expected_text,
        "text pieces are not the source minus non-text pieces"
    );
}

/// A random char boundary inside `block_range`.
fn random_boundary(source: &str, block_range: &Range<usize>, rng: &mut SplitMix64) -> usize {
    let slice = &source[block_range.clone()];
    let count = slice.chars().count() + 1;
    let pick = rng.below(count);
    slice
        .char_indices()
        .nth(pick)
        .map(|(offset, _)| block_range.start + offset)
        .unwrap_or(block_range.end)
}

/// Carets worth sampling for a block: none, both edges, and random interior.
fn carets(source: &str, block_range: &Range<usize>, rng: &mut SplitMix64) -> Vec<Option<usize>> {
    vec![
        None,
        Some(block_range.start),
        Some(block_range.end),
        Some(random_boundary(source, block_range, rng)),
        Some(random_boundary(source, block_range, rng)),
    ]
}

/// Check one block's decorations for every sampled caret.
fn check_block(
    source: &str,
    parse: &InlineParse,
    block_range: &Range<usize>,
    rng: &mut SplitMix64,
    mask: &[bool],
) -> (usize, usize) {
    let mut hidden = 0;
    let mut widgets = 0;
    assert_against_pulldown_mask(source, parse, block_range, mask);
    for caret in carets(source, block_range, rng) {
        let pieces = decorate(parse, block_range.clone(), caret);
        assert_tiling(source, block_range, &pieces);
        assert_displayed_text(source, block_range, &pieces);
        hidden += pieces
            .iter()
            .filter(|piece| matches!(piece.kind, PieceKind::Hidden { .. }))
            .count();
        widgets += pieces
            .iter()
            .filter(|piece| matches!(piece.kind, PieceKind::Widget { .. }))
            .count();
    }
    (hidden, widgets)
}

#[test]
fn fixture_blocks_tile_exactly_for_sampled_carets() {
    let fixture = std::fs::read_to_string(fixture_path()).expect("read fixture");
    let index = BlockIndex::new(&fixture);
    let mask = document_text_mask(&fixture);
    let mut rng = SplitMix64::new(0xF1C7_0DEC);
    let mut blocks_with_nodes = 0usize;
    let mut hidden = 0usize;
    let mut widgets = 0usize;

    for block_index in 0..index.blocks().len() {
        let block_range = block_byte_range(&index, block_index);
        let parse = parse_inline_tree(&index, block_index);
        if !parse.nodes.is_empty() {
            blocks_with_nodes += 1;
        }
        let (block_hidden, block_widgets) =
            check_block(&fixture, &parse, &block_range, &mut rng, &mask);
        hidden += block_hidden;
        widgets += block_widgets;
    }

    assert!(
        blocks_with_nodes > 50,
        "fixture produced too few inline nodes ({blocks_with_nodes})"
    );
    assert!(hidden > 0, "no hidden markers in the whole fixture");
    assert!(widgets > 0, "no image widgets in the whole fixture");
}

#[test]
fn fixture_caret_reveals_flip_hidden_markers() {
    let fixture = std::fs::read_to_string(fixture_path()).expect("read fixture");
    let index = BlockIndex::new(&fixture);
    let mut checked = 0usize;
    let mut flips = 0usize;

    for block_index in 0..index.blocks().len() {
        let block_range = block_byte_range(&index, block_index);
        let parse = parse_inline_tree(&index, block_index);
        // A caret inside the first node reveals that construct and every
        // ancestor: no Hidden piece may remain whose node contains the caret.
        let Some(node) = parse.nodes.first() else {
            continue;
        };
        let caret = node.range.start;
        let pieces = decorate(&parse, block_range.clone(), Some(caret));
        assert_tiling(&fixture, &block_range, &pieces);
        for piece in &pieces {
            if let PieceKind::Hidden { marker_of } = piece.kind {
                let marker = &parse.nodes[marker_of];
                assert!(
                    !(marker.range.start <= caret && caret <= marker.range.end),
                    "marker {marker_of} {:?} stayed hidden with the caret at {caret}",
                    marker.range
                );
            }
        }
        flips += pieces
            .iter()
            .filter(|piece| matches!(piece.kind, PieceKind::Text { styles } if styles.contains(StyleSet::MARKER)))
            .count();
        checked += 1;
    }
    assert!(checked > 50, "too few blocks checked ({checked})");
    assert!(flips > 50, "too few revealed markers ({flips})");
}

#[test]
fn seeded_generated_markdown_tiles_with_random_carets() {
    const ALPHABET: &[char] = &[
        'a', 'b', ' ', '\n', '\r', '\t', '*', '_', '~', '`', '[', ']', '(', ')', '!', '<', '>',
        '@', ':', '/', '.', '\\', '&', '#', '|', '-', '"', '\'', '=', 'é', '中', '🙂',
    ];
    let mut rng = SplitMix64::new(0xD3C0_AB1E);
    let mut with_nodes = 0usize;
    for _ in 0..1500 {
        let len = rng.below(60);
        let source: String = (0..len)
            .map(|_| ALPHABET[rng.below(ALPHABET.len())])
            .collect();
        let parse = parse_inline_tree_in_block(&source, 0);
        if !parse.nodes.is_empty() {
            with_nodes += 1;
        }
        let block_range = 0..source.len();
        let mask = document_text_mask(&source);
        check_block(&source, &parse, &block_range, &mut rng, &mask);
    }
    assert!(
        with_nodes > 100,
        "generator produced too few inline nodes ({with_nodes}); the fuzz would be vacuous"
    );
}

/// One construct-heavy document with reference definitions and mixed blocks.
fn generate_document(rng: &mut SplitMix64) -> String {
    const LABELS: &[&str] = &["ref", "img", "a b", "Σ"];
    let mut doc = String::new();
    for _ in 0..2 + rng.below(8) {
        let label = LABELS[rng.below(LABELS.len())];
        match rng.below(12) {
            0 => doc.push_str(&format!("[{label}]: /url{}\n\n", rng.below(3))),
            1 => doc.push_str(&format!(
                "[{label}]: /pic{}.png \"title\"\n\n",
                rng.below(3)
            )),
            2 => doc.push_str("para *em* **strong** `code` and plain text\n\n"),
            3 => doc.push_str(&format!(
                "[text][{label}] and [{label}] and ![{label}][]\n\n"
            )),
            4 => doc.push_str(&format!("![alt *em*](img{}.png \"t\")\n\n", rng.below(3))),
            5 => doc.push_str("> quoted *em* and `code`\n\n"),
            6 => doc.push_str("- item **strong** [link](u)\n- second ~~gone~~\n\n"),
            7 => doc.push_str("| a | b |\n|---|---|\n| `x|y` | *z* |\n\n"),
            8 => doc.push_str("***both*** and **a *b* c** and [**a**](u)\n\n"),
            9 => doc.push_str("<https://x> *a\\*b* ~~<https://x> `c`~~\n\n"),
            10 => doc.push_str(&format!(
                "text {} [{}][] [{}]\n{}\n\n",
                label,
                label,
                LABELS[rng.below(LABELS.len())],
                label
            )),
            _ => doc.push_str("plain line\nsecond line with *em*\n\n"),
        }
    }
    doc
}

#[test]
fn seeded_generated_documents_tile_every_block() {
    let mut rng = SplitMix64::new(0x5EED_DEC0);
    let mut blocks_with_nodes = 0usize;
    for _ in 0..200 {
        let doc = generate_document(&mut rng);
        let index = BlockIndex::new(&doc);
        let mask = document_text_mask(&doc);
        for block_index in 0..index.blocks().len() {
            let block_range = block_byte_range(&index, block_index);
            let parse = parse_inline_tree(&index, block_index);
            if !parse.nodes.is_empty() {
                blocks_with_nodes += 1;
            }
            let _ = check_block(&doc, &parse, &block_range, &mut rng, &mask);
        }
    }
    assert!(
        blocks_with_nodes > 500,
        "generated documents produced too few inline nodes ({blocks_with_nodes})"
    );
}

/// The cached block entry point must be indistinguishable from the uncached
/// one - same pieces, same order, same kinds - for every block and sampled
/// caret of the fixture and of seeded generated documents.
#[test]
fn cached_decoration_matches_uncached_on_fixture_and_generated_documents() {
    let fixture = std::fs::read_to_string(fixture_path()).expect("read fixture");
    let mut rng = SplitMix64::new(0xCAFE_0DEC);
    let mut documents = vec![fixture];
    for _ in 0..40 {
        documents.push(generate_document(&mut rng));
    }

    let mut blocks = 0usize;
    let mut cached_decorations = 0usize;
    let mut hits = 0u64;
    let mut misses = 0u64;
    for document in &documents {
        let index = BlockIndex::new(document);
        let mut cache = InlineCache::with_capacity(index.blocks().len().max(1));
        for block_index in 0..index.blocks().len() {
            let block_range = block_byte_range(&index, block_index);
            for caret in carets(document, &block_range, &mut rng) {
                let reveal = caret.map(Reveal::caret).unwrap_or(Reveal::NONE);
                let cached = decorate_block_cached(&mut cache, &index, block_index, reveal);
                let uncached = decorate_block(&index, block_index, reveal);
                assert_eq!(
                    cached, uncached,
                    "block {block_index} of {document:?} at caret {caret:?}"
                );
                cached_decorations += 1;
            }
            blocks += 1;
        }
        hits += cache.hits();
        misses += cache.misses();
        assert!(cache.len() <= cache.capacity());
    }

    assert!(blocks > 200, "too few blocks compared ({blocks})");
    assert_eq!(
        cached_decorations,
        blocks * 5,
        "every block is decorated for the sampled carets"
    );
    assert!(
        hits > misses,
        "the cached path barely hit ({hits} hits, {misses} misses); the comparison would be vacuous"
    );
}

/// The source-slice entry point (used by layout, which has already sliced
/// the block) must produce exactly the index-based decoration, including the
/// Mermaid widget pre-check and the code-block cache fast path.
#[test]
fn source_entry_point_matches_index_entry_point() {
    let fixture = std::fs::read_to_string(fixture_path()).expect("read fixture");
    let mut rng = SplitMix64::new(0x50CE_0DEC);
    let mut documents = vec![
        fixture,
        "π — before\n\n```mermaid\ngraph TD\n  A --> B\n```\n\n```rust\nfn main() {}\n```\n\n    indented code\n\n<div>raw</div>\n\n---\n".to_string(),
    ];
    for _ in 0..10 {
        documents.push(generate_document(&mut rng));
    }

    let mut compared = 0usize;
    for document in &documents {
        let index = BlockIndex::new(document);
        let definitions = index.definitions().clone();
        let mut index_cache = InlineCache::with_capacity(index.blocks().len().max(1));
        let mut source_cache = InlineCache::with_capacity(index.blocks().len().max(1));
        for block_index in 0..index.blocks().len() {
            let block_range = block_byte_range(&index, block_index);
            let source = &document[block_range.clone()];
            for caret in carets(document, &block_range, &mut rng) {
                let reveal = caret.map(Reveal::caret).unwrap_or(Reveal::NONE);
                let expected = decorate_block_with_definitions(
                    &mut index_cache,
                    &index,
                    block_index,
                    reveal,
                    &definitions,
                    definitions.spans(),
                );
                let actual = decorate_block_with_source(
                    &mut source_cache,
                    &index,
                    block_index,
                    block_range.clone(),
                    source,
                    reveal,
                    &definitions,
                    definitions.spans(),
                );
                assert_eq!(
                    actual, expected,
                    "block {block_index} of {document:?} at caret {caret:?}"
                );
                compared += 1;
            }
        }
    }
    assert!(compared > 200, "too few comparisons ({compared})");
}

/// Block kinds that take the cache's empty-parse fast path (fences, indented
/// code, thematic breaks) and raw HTML blocks must decorate exactly like the
/// uncached parse, even when the block's text looks like inline syntax; a
/// bare `<user@example.com>` line is classified as HTML by the scanner but
/// still carries an email autolink.
#[test]
fn code_html_and_rule_blocks_decorate_identically_cached_and_uncached() {
    let document = "```rust\n*not em* [not link](u)\n```\n\n<div>\n*em* [x](u)\n</div>\n\n<user@example.com>\n\n---\n\n    indented *em*\n";
    let index = BlockIndex::new(document);
    let mut cache = InlineCache::with_capacity(8);
    for block_index in 0..index.blocks().len() {
        let range = block_byte_range(&index, block_index);
        let mut carets = vec![None, Some(range.start), Some(range.end.saturating_sub(1))];
        if range.start + 1 < range.end {
            carets.push(Some(range.start + 1));
        }
        for caret in carets {
            let reveal = caret.map(Reveal::caret).unwrap_or(Reveal::NONE);
            let cached = decorate_block_cached(&mut cache, &index, block_index, reveal);
            let uncached = decorate_block(&index, block_index, reveal);
            assert_eq!(
                cached,
                uncached,
                "block {block_index} caret {caret:?} source {:?}",
                &document[range.clone()]
            );
        }
    }
}

/// Golden constructs where the semantic oracle must hold exactly: the
/// escape-in-marker repros (F-TR-001) plus the KU-win-005/007 regression
/// shapes.
#[test]
fn curated_corpus_matches_pulldown_text_oracle() {
    let documents = [
        "[wiki](https://en.wikipedia.org/wiki/Foo_\\(bar\\))",
        "![alt](a\\*b)",
        "![a\\*b](src)",
        "[x](u \"a\\*b\")",
        "[x][a\\*b]",
        r"\*not em\* but *em*",
        r"*a\*b*",
        "`code \\* not escape`",
        "``co`de``",
        "<https://x> and <a@b.c>",
        "~~<https://x> `c`~~",
        "[a <https://x> *b*](u)",
        "[a <a@b.c> *b*](u)",
        "~~<https://x> ![i](j)~~",
        "![a *b*](i \"t\")",
        "[![alt](img)](url)",
        "[x](u \"title\") and <a@b.c>",
        "**a *b* c** and ***both***",
        "> quoted *em* and `code`\n",
        "- item **strong** [link](u)\n",
        "| a | b |\n|---|---|\n| `x|y` | *z* |\n",
        "a &amp; b and ` x ` and hard  \nbreak",
        "é中🙂 *ém* [é](中 \"🙂\")",
        "a\r\n*b*\r\nc",
        "[](u) ![](i)",
        "\\* \\\\ \\`",
    ];
    for source in documents {
        let parse = parse_inline_tree_in_block(source, 0);
        let mask = document_text_mask(source);
        assert_against_pulldown_mask(source, &parse, &(0..source.len()), &mask);
    }
}

#[test]
fn crlf_and_multibyte_blocks_tile() {
    let doc = "# é中🙂\r\n\r\n*ém* and **中** and `🙂`\r\n\r\n> quote [é](中 \"🙂\")\r\n";
    let index = BlockIndex::new(doc);
    let mask = document_text_mask(doc);
    let mut rng = SplitMix64::new(0x0C12_0F00);
    for block_index in 0..index.blocks().len() {
        let block_range = block_byte_range(&index, block_index);
        let parse = parse_inline_tree(&index, block_index);
        check_block(doc, &parse, &block_range, &mut rng, &mask);
    }
}

#[test]
fn empty_document_has_no_blocks_to_decorate() {
    let index = BlockIndex::new("");
    assert!(index.blocks().is_empty());
    let parse = parse_inline_tree(&index, 0);
    assert!(decorate(&parse, 0..0, None).is_empty());
}
