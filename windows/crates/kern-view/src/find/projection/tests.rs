//! Differential checks against constructing every block's full display map.
use super::*;
use kern_core::{InlineCache, Reveal};

fn reference(
    index: &BlockIndex,
    definitions: Option<&DefinitionMap>,
    mut cancelled: impl FnMut() -> bool,
) -> Option<SearchDocument> {
    let source = index.text_buffer().clone();
    if index.is_source() {
        return Some(SearchDocument::plain(source));
    }
    let mut scratch = Vec::new();
    let mut view = Projection {
        text: String::with_capacity(source.len_bytes()),
        ..Projection::default()
    };
    let mut cache = InlineCache::with_capacity(1);
    let mut cursor = 0;
    for position in 0..index.blocks().len() {
        if cancelled() {
            return None;
        }
        let map = DisplayMap::build_with_definitions(
            &mut cache,
            index,
            position,
            Reveal::NONE,
            0,
            true,
            definitions,
        );
        view.gap(&source, cursor..map.block().start);
        if index.blocks()[position].starts_block()
            && (index.blocks()[position].shared_syntax()
                || map.entries().iter().any(|e| {
                    matches!(e.kind, DisplayKind::Hidden(None) | DisplayKind::Math { .. })
                }))
        {
            let definitions = definitions.unwrap_or_else(|| index.definitions());
            if let Some(tree) = index.shared_inline_tree(position, definitions) {
                Markup::extend(&mut view.markup, tree, &mut scratch);
            } else {
                let parsed = cache.parse_tree_with_source(
                    index,
                    position,
                    definitions,
                    map.source(),
                    map.block().start,
                );
                Markup::extend(&mut view.markup, &parsed, &mut scratch);
            }
        }
        view.append(&map);
        cursor = map.block().end;
    }
    view.gap(&source, cursor..source.len_bytes());
    let identity = view.text.len() == source.len_bytes() && view.parts.identity();
    Some(SearchDocument {
        source,
        visible: (!identity).then_some(view),
    })
}

#[test]
fn rendered_projection_matches_maps_across_scanner_and_page_boundaries() {
    let samples = [
        "",
        "   \n\r\n  ",
        "\nα *b* [bold **name**](a \"b\") ~~x~~ `code` <url:test>\\* $\\frac{a}{b}$ and 🩷\n\n",
        "\n# [x] Heading\n\n> [!WARNING]- title\n> text\n\n1. [x] job\n    - line\n      - [ ] nested\n\n",
        "a | `b|c`\n---|---\n![alt](a.png)|$x$\n\n- - -\n",
        "\n> q\n> # nested\n> [label][foo]\n\n[foo]: /a\n\n[foo][]\n\n",
        "```mermaid\nflowchart TD\nA-->B\n```\n\n$$x^2$$\n\n$$\n\\alpha\n$$\n\n",
        "a $bold\r\n跨行$ & \\* ![alt](source)\r\n\r\n\tindented\r\n\r\n<h1>HTML</h1>\n",
    ];
    for eol in ["\n", "\r\n"] {
        let large = format!(
            "## long\n\n_{}tail_\n\n{}\n\n1. end\n",
            "📝bold **x** words ".repeat(5000),
            samples.join("\n").repeat(8)
        );
        for input in samples.into_iter().chain([large.as_str()]) {
            let original = input.replace("\r\n", "\n").replace('\n', eol);
            let index = BlockIndex::interactive_snapshot(TextBuffer::from_text(&original), false);
            let fast = SearchDocument::build(&index, None, || false).unwrap();
            let full = reference(&index, None, || false).unwrap();
            assert_eq!(fast, full);
            for lanes in [2, 3, 8] {
                let parallel = SearchDocument::split_build(&index, lanes, &|| false).unwrap();
                assert_eq!(fast, parallel);
            }
            for term in [
                "name", "job", "foo", "tail", "é", "A", "x", "📝", "a/b", "\n", "",
            ] {
                let a = fast.search(term, || false).unwrap();
                let b = full.search(term, || false).unwrap();
                assert_eq!(a.matches(), b.matches());
            }
        }
    }
}

#[test]
fn worker_sections_join_plain_runs_and_still_replace_across_markup() {
    for raw in [
        "\n# abc\n\n**def**\n\n",
        "a\n\nb\n\n",
        "한글 📝\n\nβ\r\n\t\r\n",
    ] {
        let index = BlockIndex::interactive(&raw.repeat(10000), false);
        let reference = SearchDocument::build(&index, None, || false).unwrap();
        let parallel = SearchDocument::split_build(&index, 7, &|| false).unwrap();
        assert_eq!(reference, parallel);
        for term in ["abc\n\ndef", "a\n\nb", "β", "📝", "b\n\na"] {
            let a = reference.search(term, || false).unwrap();
            let b = parallel.search(term, || false).unwrap();
            assert_eq!(a.matches(), b.matches());
            assert_eq!(
                reference.replacement(&a, "done", true),
                parallel.replacement(&b, "done", true)
            );
        }
    }
    let index = BlockIndex::interactive(&"**b**\n\n".repeat(40000), false);
    let count = std::sync::atomic::AtomicUsize::new(0);
    assert!(SearchDocument::split_build(&index, 4, &|| count
        .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        > 40)
    .is_none());
}

#[test]
fn mixed_unicode_and_incomplete_markers_match_full_display_maps() {
    // Include malformed, overlapping and nested syntax while typing. A
    // stream of source positions has to remain monotone through all of it.
    let atoms = [
        "x",
        "한글",
        " ",
        "\u{301}",
        "é",
        "🔍",
        "\r\n",
        "\n\n",
        "> ",
        "# ",
        "*",
        "_",
        "~~",
        "(",
        ")",
        "[",
        "](",
        "[link](url)",
        "<https://example.org/>",
        "![]()",
        "!",
        "\\*",
        "\\\\",
        "\\a",
        "`",
        "``",
        "```",
        "    ",
        "- ",
        "[]",
        "-",
        "3. ",
        "|",
        "\\",
        "$",
        "$x$",
        "$$\\frac{a}{b}$$",
        "x^2",
        "\\alpha",
        "[title][id]",
        "\n[id]: /r\n",
        "\\`",
        " *[**x**](u)* ",
        "\n------\n",
        "[x] ",
        "😀\u{200d}💨",
        "\n",
        " ",
        "\t",
        "\r",
    ];
    let mut seed = 0x40d5d676b9d9bf80_u64;
    for n in 0..768 {
        let mut raw = String::new();
        for _ in 0..(n % 93 + 5) {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            raw.push_str(atoms[seed as usize % atoms.len()]);
        }
        let index = BlockIndex::interactive_snapshot(TextBuffer::from_text(&raw), false);
        let full = reference(&index, None, || false).unwrap();
        let fast = SearchDocument::build(&index, None, || false).unwrap();
        assert_eq!(fast, full, "input {raw:?}");
        if n % 11 == 0 {
            assert_eq!(
                fast,
                SearchDocument::split_build(&index, 4, &|| false).unwrap(),
                "input {raw:?}"
            );
        }
        for term in ["x", "é", "a", "[", "🔍", "💨", "\n"] {
            let results = fast.search(term, || false).unwrap();
            for source in results.matches().iter() {
                assert!(
                    raw.get(source.clone()).is_some(),
                    "input {raw:?} hit {source:?}"
                );
            }
            if !results.matches().is_empty() {
                let _ = fast.replacement(&results, "변경", true);
            }
        }
    }
}
