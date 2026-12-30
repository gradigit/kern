//! Cross-block reference resolution.
//!
//! Link reference definitions are document-global, so `[foo]` in one block
//! must resolve against `[foo]: /url` in another. These tests drive the public
//! entry points ([`DefinitionMap`], [`parse_inlines_with`], [`parse_inlines`])
//! and include a seeded randomized differential test against a whole-document
//! `pulldown-cmark` parse.

use std::hint::black_box;
use std::ops::Range;
use std::time::{Duration, Instant};

use kern_core::rng::SplitMix64;
use kern_core::{
    parse_inlines, parse_inlines_with, BlockIndex, DefinitionMap, InlineKind, InlineSpan,
};
use pulldown_cmark::{Event, LinkType, Options, Parser, Tag};

/// Same explicit GFM option set the core uses.
const GFM: Options = Options::ENABLE_TABLES
    .union(Options::ENABLE_STRIKETHROUGH)
    .union(Options::ENABLE_TASKLISTS);

fn span_text<'a>(text: &'a str, span: &InlineSpan) -> &'a str {
    &text[span.range.clone()]
}

/// Every inline span of every block, in document order.
fn all_block_spans(index: &BlockIndex, definitions: &DefinitionMap) -> Vec<InlineSpan> {
    (0..index.blocks().len())
        .flat_map(|block| parse_inlines_with(index, block, definitions))
        .collect()
}

/// Only the link/image spans of every block.
fn block_link_spans(index: &BlockIndex, definitions: &DefinitionMap) -> Vec<InlineSpan> {
    all_block_spans(index, definitions)
        .into_iter()
        .filter(|span| matches!(span.kind, InlineKind::Link | InlineKind::Image))
        .collect()
}

/// Link/image spans of a whole-document pulldown parse (the oracle).
///
/// Angle-bracket autolinks are excluded: they are `Link` events in pulldown
/// but [`InlineKind::Autolink`] spans in the core.
fn document_link_spans(text: &str) -> Vec<InlineSpan> {
    let mut spans = Vec::new();
    for (event, mut range) in Parser::new_ext(text, GFM).into_offset_iter() {
        let (kind, link_type) = match event {
            Event::Start(Tag::Link { link_type, .. }) => {
                if matches!(link_type, LinkType::Autolink | LinkType::Email) {
                    continue;
                }
                (InlineKind::Link, link_type)
            }
            Event::Start(Tag::Image { link_type, .. }) => (InlineKind::Image, link_type),
            _ => continue,
        };
        // The pinned parser reports a collapsed resolution, but its
        // offset excludes the empty brackets that it consumed. Check the
        // exact input bytes before requiring the whole construct below.
        if link_type == LinkType::Collapsed {
            assert_eq!(&text[range.end..range.end + 2], "[]");
            range.end += 2;
        }
        spans.push(InlineSpan { kind, range });
    }
    spans
}

/// Byte range of block `block_index` in the document.
fn block_byte_range(index: &BlockIndex, block_index: usize) -> Range<usize> {
    let buffer = index.text_buffer();
    let block = &index.blocks()[block_index];
    let start = buffer.char_to_byte(block.range.start);
    start..start + buffer.slice(block.range.clone()).len()
}

#[test]
fn definition_continuation_does_not_invent_links() {
    // F-AR-001 repros: a bracketed token inside a multi-line title, and a
    // definition directly after a title continuation. The whole-document
    // parse emits no link, so no per-block span may cover definition text.
    for doc in [
        "[foo]: /url\n  \"see [bar]\"\n\n[bar]: /b\n",
        "[foo]: /url\n  \"title\"\n[bar]: /b\n",
    ] {
        let index = BlockIndex::new(doc);
        let definitions = DefinitionMap::from_index(&index);
        let block_spans = block_link_spans(&index, &definitions);
        let whole = document_link_spans(doc);
        assert!(whole.is_empty(), "{doc:?}: {whole:?}");
        assert!(block_spans.is_empty(), "{doc:?}: invented {block_spans:?}");
    }
}

#[test]
fn table_and_definition_boundaries_keep_document_links() {
    // F-AR-002 repros: a pipe-less table continuation and `[b] [c]: /x`
    // followed by a definition-looking line. The document resolves `[a]`;
    // per-block parsing must too.
    for doc in [
        "[a]: /url\n\n| x |\n|---|\n[a]: /url\n",
        "[a]: /url\n\n[b] [c]: /x\n[a]: /second\n",
    ] {
        let index = BlockIndex::new(doc);
        let definitions = DefinitionMap::from_index(&index);
        let block_spans = block_link_spans(&index, &definitions);
        let whole = document_link_spans(doc);
        assert!(!whole.is_empty(), "{doc:?}");
        assert_eq!(block_spans, whole, "{doc:?}");
    }
}

#[test]
fn definitions_resolve_before_and_after_use() {
    for doc in ["[foo]: /url\n\nuse [foo]\n", "use [foo]\n\n[foo]: /url\n"] {
        let index = BlockIndex::new(doc);
        let definitions = DefinitionMap::from_index(&index);
        assert_eq!(definitions.len(), 1, "{doc:?}");
        let spans = block_link_spans(&index, &definitions);
        assert_eq!(spans.len(), 1, "{doc:?}: {spans:?}");
        assert_eq!(spans[0].kind, InlineKind::Link, "{doc:?}");
        assert_eq!(span_text(doc, &spans[0]), "[foo]", "{doc:?}");

        // The default entry point (which builds the map itself) agrees.
        let block = index
            .blocks()
            .iter()
            .position(|block| block.leaf == kern_core::BlockKind::Paragraph)
            .expect("paragraph");
        assert_eq!(
            parse_inlines(&index, block),
            parse_inlines_with(&index, block, &definitions)
        );
    }
}

#[test]
fn duplicate_labels_use_the_first_definition() {
    let doc = "[foo]: /first\n\n[foo]: /second\n\n[foo]\n";
    let index = BlockIndex::new(doc);
    let definitions = DefinitionMap::from_index(&index);
    assert_eq!(definitions.len(), 1);
    assert_eq!(definitions.get("foo").unwrap().destination, "/first");
    let spans = block_link_spans(&index, &definitions);
    assert_eq!(spans.len(), 1);
    assert_eq!(span_text(doc, &spans[0]), "[foo]");
}

#[test]
fn labels_match_case_insensitively_and_ignore_whitespace() {
    let doc = "[  Foo   Bar  ]: /url\n\n[foo bar] and [FOO\tBAR] and [Foo\n  Bar]\n";
    let index = BlockIndex::new(doc);
    let definitions = DefinitionMap::from_index(&index);
    assert_eq!(definitions.len(), 1);
    assert!(definitions.get("foo bar").is_some());
    let spans = block_link_spans(&index, &definitions);
    assert_eq!(spans.len(), 3, "{spans:?}");
    for span in &spans {
        assert_eq!(span.kind, InlineKind::Link);
        assert!(span_text(doc, span).starts_with('['), "{span:?}");
    }
}

/// `[ref]: /url` plus image `[img]: /pic.png`, then every reference form.
fn forms_document() -> &'static str {
    "[ref]: /url\n[img]: /pic.png \"t\"\n\n[text][ref] [ref][] [ref] ![alt][img] ![img]\n"
}

#[test]
fn full_collapsed_shortcut_and_image_references_resolve() {
    let doc = forms_document();
    let index = BlockIndex::new(doc);
    let definitions = DefinitionMap::from_index(&index);
    let spans = block_link_spans(&index, &definitions);
    let texts: Vec<&str> = spans.iter().map(|span| span_text(doc, span)).collect();
    let kinds: Vec<InlineKind> = spans.iter().map(|span| span.kind).collect();
    assert_eq!(
        texts,
        vec!["[text][ref]", "[ref][]", "[ref]", "![alt][img]", "![img]"]
    );
    assert_eq!(
        kinds,
        vec![
            InlineKind::Link,
            InlineKind::Link,
            InlineKind::Link,
            InlineKind::Image,
            InlineKind::Image,
        ]
    );
}

#[test]
fn missing_references_produce_no_spans() {
    let doc = "[nope] and [text][missing] and ![img][also-missing]\n";
    let index = BlockIndex::new(doc);
    let definitions = DefinitionMap::from_index(&index);
    assert!(definitions.is_empty());
    assert!(block_link_spans(&index, &definitions).is_empty());

    // A defined label with an undefined second label resolves to nothing.
    let doc = "[foo]: /url\n\n[foo][nope]\n";
    let index = BlockIndex::new(doc);
    let definitions = DefinitionMap::from_index(&index);
    assert_eq!(definitions.len(), 1);
    assert!(block_link_spans(&index, &definitions).is_empty());
}

#[test]
fn multiline_definitions_resolve() {
    for doc in [
        "[foo]: /url\n  \"title\"\n\n[foo]\n",
        "[foo]:\n  /url\n\n[foo]\n",
        "[foo]: /url \"title\"\n\n[foo]\n",
    ] {
        let index = BlockIndex::new(doc);
        let definitions = DefinitionMap::from_index(&index);
        let definition = definitions.get("foo").unwrap_or_else(|| panic!("{doc:?}"));
        assert_eq!(definition.destination, "/url", "{doc:?}");
        let spans = block_link_spans(&index, &definitions);
        assert_eq!(spans.len(), 1, "{doc:?}");
        assert_eq!(span_text(doc, &spans[0]), "[foo]", "{doc:?}");
    }
}

/// `[foo]: /url` plus a use of `[foo]`.
const EDIT_DOCUMENT: &str = "[foo]: /url\n\nsee [foo]\n";

#[test]
fn editing_a_definition_invalidates_dependent_spans() {
    let mut index = BlockIndex::new(EDIT_DOCUMENT);
    let base = DefinitionMap::from_index(&index);
    assert_eq!(block_link_spans(&index, &base).len(), 1);

    // Rename the definition's label: the use no longer resolves.
    index.apply_edit(1..4, "bar");
    let renamed = DefinitionMap::from_index(&index);
    assert_ne!(base.fingerprint(), renamed.fingerprint());
    assert!(renamed.get("foo").is_none());
    assert!(renamed.get("bar").is_some());
    assert!(block_link_spans(&index, &renamed).is_empty());

    // Rename the use to match: the span comes back.
    let use_start = index.text_buffer().to_string().find("[foo]").expect("use");
    let use_start = index.text_buffer().byte_to_char(use_start);
    index.apply_edit(use_start + 1..use_start + 4, "bar");
    let matched = DefinitionMap::from_index(&index);
    assert_eq!(renamed.fingerprint(), matched.fingerprint());
    assert_eq!(block_link_spans(&index, &matched).len(), 1);

    // Retarget the destination: the span survives, its epoch does not.
    let dest = index.text_buffer().to_string().find("/url").expect("dest");
    let dest = index.text_buffer().byte_to_char(dest);
    index.apply_edit(dest..dest + 4, "/other");
    let retargeted = DefinitionMap::from_index(&index);
    assert_ne!(matched.fingerprint(), retargeted.fingerprint());
    assert_ne!(matched.epoch("bar"), retargeted.epoch("bar"));
    assert_eq!(retargeted.get("bar").unwrap().destination, "/other");
    assert_eq!(block_link_spans(&index, &retargeted).len(), 1);

    // An unrelated edit leaves the definitions untouched.
    let end = index.text_buffer().len_chars();
    index.apply_edit(end..end, "more text\n");
    let unrelated = DefinitionMap::from_index(&index);
    assert_eq!(retargeted.fingerprint(), unrelated.fingerprint());
    assert_eq!(retargeted.epoch("bar"), unrelated.epoch("bar"));
}

#[test]
fn normalization_matches_the_document_parser() {
    // (definition label, use label, resolves according to pulldown/CommonMark)
    let cases = [
        // Full Unicode case folding.
        ("Σ", "ς", true),
        ("Σ", "σ", true),
        ("ß", "SS", true),
        ("ẞ", "ß", true),
        ("ﬁ", "FI", true),
        ("ı", "I", false),
        // Only ASCII whitespace collapses; NBSP and em-space are content.
        ("a\u{a0}b", "a b", false),
        ("a b", "a\u{a0}b", false),
        ("a\u{2003}b", "a b", false),
        // Ordinary trimming and collapsing.
        (" Foo\tBar ", "foo bar", true),
    ];
    for (definition, use_label, expected) in cases {
        let doc = format!("[{definition}]: /url\n\n[{use_label}]\n");
        let index = BlockIndex::new(&doc);
        let definitions = DefinitionMap::from_index(&index);
        let block_spans = block_link_spans(&index, &definitions);
        let whole = document_link_spans(&doc);
        assert_eq!(!whole.is_empty(), expected, "pulldown disagrees on {doc:?}");
        assert_eq!(block_spans, whole, "{doc:?}");
        assert_eq!(definitions.len(), 1, "{doc:?}");
    }
}

#[test]
fn definition_map_is_deterministic() {
    // NBSP is label content, not a separator, so these are two definitions -
    // and `RefDefs` (a randomized HashMap) must not leak its iteration order
    // into the map. Exact case folding means two pulldown-distinct labels can
    // no longer collide in our map, so determinism is simply that repeated
    // builds agree.
    let doc = "[a b]: /first\n[a\u{a0}b]: /second\n\n[a b] [a\u{a0}b]\n";
    let mut fingerprints = std::collections::BTreeSet::new();
    let mut epochs = std::collections::BTreeSet::new();
    for _ in 0..50 {
        let index = BlockIndex::new(doc);
        let definitions = DefinitionMap::from_index(&index);
        assert_eq!(definitions.len(), 2);
        assert_eq!(definitions.get("a b").unwrap().destination, "/first");
        assert_eq!(definitions.get("a\u{a0}b").unwrap().destination, "/second");
        fingerprints.insert(definitions.fingerprint());
        epochs.insert(definitions.epoch("a b"));
    }
    assert_eq!(fingerprints.len(), 1, "nondeterministic fingerprint");
    assert_eq!(epochs.len(), 1, "nondeterministic epoch");
}

#[test]
fn epoch_distinguishes_duplicate_identity_and_empty_title() {
    // Removing an identical earlier duplicate changes only the surviving
    // definition's block identity: the resolution fingerprint stays, the
    // epoch does not.
    let mut index = BlockIndex::new("[a]: /url\n\n[a]: /url\n\n[a]\n");
    let before = DefinitionMap::from_index(&index);
    assert_eq!(before.get("a").unwrap().block_id, Some(0));
    let second = index.text_buffer().to_string()[1..].find("[a]").unwrap() + 1;
    let second = index.text_buffer().byte_to_char(second);
    index.apply_edit(0..second, "");
    let after = DefinitionMap::from_index(&index);
    assert_ne!(
        before.get("a").unwrap().block_id,
        after.get("a").unwrap().block_id
    );
    assert_eq!(before.fingerprint(), after.fingerprint());
    assert_ne!(before.epoch("a"), after.epoch("a"));

    // An empty title is not the same as no title.
    let no_title = DefinitionMap::from_text("[a]: /url\n");
    let empty_title = DefinitionMap::from_text("[a]: /url \"\"\n");
    assert_eq!(no_title.get("a").unwrap().title, None);
    assert_eq!(empty_title.get("a").unwrap().title.as_deref(), Some(""));
    assert_ne!(no_title.epoch("a"), empty_title.epoch("a"));
    assert_ne!(no_title.fingerprint(), empty_title.fingerprint());
}

#[test]
fn default_entry_point_uses_the_cached_definition_map() {
    let mut index = BlockIndex::new("[foo]: /url\n\nsee [foo]\n");
    let block = index
        .blocks()
        .iter()
        .position(|block| block.leaf == kern_core::BlockKind::Paragraph)
        .expect("paragraph");
    assert_eq!(
        index.definitions().fingerprint(),
        DefinitionMap::from_index(&index).fingerprint()
    );
    assert_eq!(
        parse_inlines(&index, block),
        parse_inlines_with(&index, block, index.definitions())
    );

    // The cache is invalidated by an edit: the use stops resolving.
    let def = index
        .text_buffer()
        .to_string()
        .find("[foo]")
        .expect("definition");
    let def = index.text_buffer().byte_to_char(def);
    index.apply_edit(def + 1..def + 4, "bar");
    assert!(index.definitions().get("foo").is_none());
    assert!(index.definitions().get("bar").is_some());
    assert!(block_link_spans(&index, index.definitions()).is_empty());
}

#[test]
fn default_entry_point_is_not_quadratic_in_blocks() {
    // A sweep over every block must scale with the document, not with
    // blocks x document: tripling the document (3x blocks, 3x text) is ~3x
    // when the definition map is cached and ~9x when it is rebuilt per block.
    let unit = "# heading\n\nparagraph with [ref] and [ref][] and ![img][ref]\n\n[ref]: /url\n\n[img]: /i.png\n\n";
    let sweep = |repeats: usize| -> Duration {
        let index = BlockIndex::new(&unit.repeat(repeats));
        let mut best = Duration::MAX;
        for _ in 0..3 {
            let started = Instant::now();
            let mut spans = 0usize;
            for block in 0..index.blocks().len() {
                spans += parse_inlines(&index, block).len();
            }
            black_box(spans);
            best = best.min(started.elapsed());
        }
        best
    };
    let small = sweep(150);
    let large = sweep(450);
    assert!(
        large.as_nanos() <= small.as_nanos() * 5,
        "parse_inlines is quadratic in blocks: 150 units={small:?} 450 units={large:?}"
    );
}

// ---------------------------------------------------------------------------
// Seeded differential test against a whole-document parse
// ---------------------------------------------------------------------------

const LABELS: &[&str] = &[
    "alpha", "beta", "gamma", "a b", "img", "Σ", "ς", "ß", "ẞ", "ﬁ",
];

fn random_case(rng: &mut SplitMix64, label: &str) -> String {
    label
        .chars()
        .map(|ch| {
            if rng.below(2) == 0 {
                ch.to_ascii_uppercase()
            } else {
                ch
            }
        })
        .collect()
}

/// Randomize the whitespace inside a label: single, double, tab, line break or
/// a non-breaking space (which CommonMark does *not* collapse).
fn random_label_space(rng: &mut SplitMix64, label: &str) -> String {
    let mut out = String::new();
    for word in label.split(' ') {
        if !out.is_empty() {
            match rng.below(7) {
                0 => out.push_str("  "),
                1 => out.push('\t'),
                2 => out.push('\n'),
                3 => out.push('\u{a0}'),
                _ => out.push(' '),
            }
        }
        out.push_str(word);
    }
    out
}

/// A random reference construct, with a label rendered in random case and
/// whitespace. Link text is plain (or one nested emphasis), so the resolved
/// range is the whole construct.
fn random_reference(rng: &mut SplitMix64) -> String {
    let label = LABELS[rng.below(LABELS.len())];
    let spaced = random_label_space(rng, label);
    let rendered = random_case(rng, &spaced);
    match rng.below(7) {
        // Plain link text, or nested emphasis so the link spans split.
        0 if rng.below(2) == 0 => format!("[text][{rendered}]"),
        0 => format!("[a *b*][{rendered}]"),
        1 => format!("[{rendered}][]"),
        2 => format!("[{rendered}]"),
        3 => format!("![alt][{rendered}]"),
        4 => format!("![{rendered}]"),
        5 => format!("[{rendered}][missing{}]", rng.below(3)),
        _ => {
            let other = LABELS[rng.below(LABELS.len())];
            format!("[{rendered}][{}]", random_case(rng, other))
        }
    }
}

fn random_definition_label(rng: &mut SplitMix64) -> String {
    let label = LABELS[rng.below(LABELS.len())];
    let spaced = random_label_space(rng, label);
    random_case(rng, &spaced)
}

fn generate_document(rng: &mut SplitMix64) -> String {
    let mut doc = String::new();
    for _ in 0..2 + rng.below(10) {
        match rng.below(16) {
            // Definition, in every shape that has bent block boundaries.
            0..=3 => {
                let rendered = random_definition_label(rng);
                match rng.below(8) {
                    // Inside a blockquote.
                    0 => doc.push_str(&format!("> [{rendered}]: /quoted{}\n\n", rng.below(3))),
                    // Inside a list item.
                    1 => doc.push_str(&format!("- [{rendered}]: /listed{}\n\n", rng.below(3))),
                    // Multi-line title containing a bracketed token.
                    2 => {
                        let other = random_definition_label(rng);
                        doc.push_str(&format!(
                            "[{rendered}]: /url{}\n  \"see [{other}]\"\n\n",
                            rng.below(3)
                        ));
                    }
                    // Definition immediately after a title continuation.
                    3 => {
                        let other = random_definition_label(rng);
                        doc.push_str(&format!(
                            "[{rendered}]: /url\n  \"title\"\n[{other}]: /after\n\n"
                        ));
                    }
                    // Destination on the next line.
                    4 => doc.push_str(&format!("[{rendered}]:\n  /next{}\n\n", rng.below(3))),
                    // Title on the definition line.
                    5 => doc.push_str(&format!("[{rendered}]: /url \"t{}\"\n\n", rng.below(3))),
                    _ => doc.push_str(&format!("[{rendered}]: /dest{}\n\n", rng.below(4))),
                }
            }
            // Paragraph of reference constructs.
            4..=7 => {
                for _ in 0..1 + rng.below(4) {
                    doc.push_str(&random_reference(rng));
                    doc.push(' ');
                }
                doc.push_str("\n\n");
            }
            // Table followed by a definition-looking line: pulldown keeps it
            // as a table row.
            8 => {
                let label = random_definition_label(rng);
                doc.push_str(&format!("| x |\n|---|\n[{label}]: /in-table\n\n"));
            }
            // `[b] [c]: /x` is not a definition; the next line is a use.
            9 => {
                let label = random_definition_label(rng);
                doc.push_str(&format!("[b] [c]: /x\n[{label}]: /second\n\n"));
            }
            // Reference inside a blockquote.
            10 => {
                doc.push_str("> quoted ");
                doc.push_str(&random_reference(rng));
                doc.push_str("\n\n");
            }
            // References inside list items.
            11 => {
                doc.push_str("- item ");
                doc.push_str(&random_reference(rng));
                doc.push_str("\n- second ");
                doc.push_str(&random_reference(rng));
                doc.push_str("\n\n");
            }
            // Inline links, emphasis and code mixed with brackets.
            12 => {
                doc.push_str(&format!(
                    "[inline](https://x) *em* `code [{}]` {}",
                    LABELS[rng.below(LABELS.len())],
                    random_reference(rng)
                ));
                doc.push_str("\n\n");
            }
            // Multi-line paragraph with references.
            13 => {
                doc.push_str(&random_reference(rng));
                doc.push('\n');
                doc.push_str(&random_reference(rng));
                doc.push_str("\n\n");
            }
            // Definition-like line in the middle of a paragraph: not a
            // definition, the label is a shortcut use.
            14 => {
                let label = random_definition_label(rng);
                doc.push_str(&format!("text line\n[{label}]: /not-a-def\n\n"));
            }
            // Definition followed by a heading without a blank line.
            _ => {
                let rendered = random_definition_label(rng);
                doc.push_str(&format!("[{rendered}]: /url\n# heading\n\n"));
            }
        }
    }
    doc
}

/// Compare the per-block resolution of `doc` against a whole-document parse.
///
/// The oracle is pulldown-cmark itself (the project's Markdown oracle), so this
/// validates cross-block composition, offset mapping, callback wiring and the
/// definition map against the document parser - not CommonMark conformance.
///
/// - The definition map must agree with pulldown's own reference table for
///   every label (destination and title).
/// - Every whole-document link/image construct that lies inside one block must
///   be exactly tiled by that block's spans (so a reference the document
///   resolves cannot be missed per block, nested markup included).
/// - Every per-block link/image span must lie inside some whole-document
///   link/image construct (so per-block parsing cannot invent one).
///
/// Returns `(resolved reference constructs, skipped constructs)`, for the
/// non-vacuity and zero-skip checks.
fn assert_matches_whole_document(doc: &str) -> (usize, usize) {
    let index = BlockIndex::new(doc);
    let definitions = DefinitionMap::from_index(&index);
    let all_spans = all_block_spans(&index, &definitions);
    let block_links = block_link_spans(&index, &definitions);
    let whole = document_link_spans(doc);

    // Normalization and first-wins must agree with pulldown's reference table.
    let parser = Parser::new_ext(doc, GFM);
    let oracle = parser.reference_definitions();
    for (label, definition) in definitions.iter() {
        let matching = oracle
            .get(label)
            .unwrap_or_else(|| panic!("pulldown has no definition for {label:?} in {doc:?}"));
        assert_eq!(
            definition.destination,
            matching.dest.as_ref(),
            "destination of {label:?} in {doc:?}"
        );
        assert_eq!(
            definition.title.as_deref(),
            matching.title.as_deref(),
            "title of {label:?} in {doc:?}"
        );
    }

    let mut resolved_references = 0usize;
    let mut skipped = 0usize;
    for construct in &whole {
        let containing = (0..index.blocks().len()).find(|&block| {
            let range = block_byte_range(&index, block);
            range.start <= construct.range.start && construct.range.end <= range.end
        });
        if containing.is_none() {
            // A construct spanning a block boundary cannot be reproduced by
            // per-block parsing. The block model is expected to agree with
            // pulldown closely enough that this never happens, so it is
            // counted and asserted to be zero by the caller.
            skipped += 1;
            continue;
        }
        // Tile the construct with this block's spans.
        let mut cursor = construct.range.start;
        for span in all_spans.iter().filter(|span| {
            span.range.start < construct.range.end && construct.range.start < span.range.end
        }) {
            assert!(
                construct.range.start <= span.range.start && span.range.end <= construct.range.end,
                "span {span:?} crosses construct {construct:?} in {doc:?}"
            );
            assert_eq!(
                span.range.start, cursor,
                "gap/overlap in construct {construct:?} of {doc:?}: {all_spans:?}"
            );
            cursor = span.range.end;
        }
        assert_eq!(
            cursor, construct.range.end,
            "construct {construct:?} not fully tiled in {doc:?}: {all_spans:?}"
        );

        let text = span_text(doc, construct);
        if !text.contains("](") {
            resolved_references += 1;
        }
    }

    for span in &block_links {
        assert!(
            whole
                .iter()
                .any(|construct| construct.range.start <= span.range.start
                    && span.range.end <= construct.range.end),
            "invented span {span:?} in {doc:?}\nwhole={whole:?}\nblocks={block_links:?}"
        );
    }
    (resolved_references, skipped)
}

#[test]
fn seeded_random_documents_match_a_whole_document_parse() {
    let mut rng = SplitMix64::new(0x5EED_1234);
    let mut resolved_references = 0usize;
    for _ in 0..300 {
        let doc = generate_document(&mut rng);
        let (resolved, skipped) = assert_matches_whole_document(&doc);
        resolved_references += resolved;
        assert_eq!(skipped, 0, "construct split across blocks in {doc:?}");
    }
    assert!(
        resolved_references > 100,
        "generator resolved too few reference constructs ({resolved_references}); the fuzz would be vacuous"
    );
}
