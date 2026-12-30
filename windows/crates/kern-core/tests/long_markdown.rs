//! The editor may split a long Markdown construct for layout. Splitting must
//! preserve the same bytes, visible content, styles and marker ownership.
use kern_core::{BlockIndex, DisplayKind, DisplayMap, InlineCache, Reveal, StyleSet};

#[derive(Debug, PartialEq)]
struct Projection {
    visible: String,
    styles: Vec<(std::ops::Range<usize>, StyleSet)>,
    widgets: Vec<usize>,
}
fn projection(index: &BlockIndex, reveal: Reveal) -> Projection {
    let mut result = Projection {
        visible: String::new(),
        styles: Vec::new(),
        widgets: Vec::new(),
    };
    let mut cache = InlineCache::with_capacity(2);
    for i in 0..index.blocks().len() {
        let map = DisplayMap::build_cached_with_tasks(&mut cache, index, i, reveal, 0, true);
        result.visible.push_str(&map.display_text());
        for item in map.entries() {
            match &item.kind {
                DisplayKind::Text { styles } => {
                    let range = item.source.clone();
                    if let Some((prev, previous)) = result.styles.last_mut() {
                        if prev.end == range.start && previous == styles {
                            prev.end = range.end;
                            continue;
                        }
                    }
                    result.styles.push((range, *styles));
                }
                DisplayKind::Widget { .. } => result.widgets.push(item.source.start),
                _ => {}
            }
        }
    }
    result
}
fn check(text: &str) {
    let rich = BlockIndex::new(text);
    let paged = BlockIndex::interactive(text, false);
    let start = paged.block_byte_range(0).unwrap().end;
    for reveal in [
        Reveal::NONE,
        Reveal::caret(start),
        Reveal::caret(1),
        Reveal::caret(text.len() - 2),
    ] {
        let expected = projection(&rich, reveal);
        let actual = projection(&paged, reveal);
        if actual != expected {
            let first = actual
                .visible
                .bytes()
                .zip(expected.visible.bytes())
                .position(|(a, b)| a != b);
            panic!("projection differs with {reveal:?} at byte {first:?}, lengths {}/{}, styles {:?}/{:?}, widgets {:?}/{:?}",actual.visible.len(),expected.visible.len(),actual.styles.iter().take(4).collect::<Vec<_>>(),expected.styles.iter().take(4).collect::<Vec<_>>(),actual.widgets.iter().take(4).collect::<Vec<_>>(),expected.widgets.iter().take(4).collect::<Vec<_>>());
        }
    }
}

#[test]
fn paragraph_markup_and_nested_links_survive_page_edges() {
    for n in [2030, 2045, 2047, 2049] {
        let doc = format!(
            "{}**굵은 [표시 *label*](https://example.com) text** {} ~~gone~~ `code`",
            "a".repeat(n),
            "写".repeat(34000)
        );
        check(&doc);
        let index = BlockIndex::interactive(&doc, false);
        assert!(index.blocks().len() > 15);
        let start = doc.find("label").unwrap();
        let at = index
            .blocks()
            .partition_point(|b| b.range.start <= index.text_buffer().byte_to_char(start))
            - 1;
        let tree = index.parse_inline_tree(at);
        assert_eq!(tree.links.len(), 1);
        assert_eq!(&doc[tree.links[0].label.clone()], "표시 *label*");
    }
}

#[test]
fn one_construct_can_span_many_pages() {
    check(&format!(
        "An **outer {}content** end",
        "한글 _em_ x ".repeat(4200)
    ));
    check(&format!("A **{}**.", "한국어".repeat(16000)));
    check(&format!(
        "{}{}{}",
        "a".repeat(2043),
        "![icon](logo.png)",
        "b".repeat(36000)
    ));
    check(&format!(
        "{}{}{}",
        "a".repeat(2045),
        "$x^2 + y^2$",
        "b".repeat(39000)
    ));
    check(&format!(
        "{} [visible][k]{} \n\n[k]: /path\n",
        "a".repeat(2042),
        "x".repeat(36000)
    ));
    check(&format!(
        "{} End",
        "zero **one** `two` [three](./three) ".repeat(1200)
    ));
}

#[test]
fn long_fences_and_open_fences_keep_their_marker_rules() {
    for fence in ["```", "~~~~"] {
        let body = format!("{fence}rust\n{}", "let x = 5;\r\n".repeat(3600));
        check(&body);
        check(&format!("{body}{fence}\n\n# Done\n"));
        check(&format!("{body}```not a closer\n{fence}"));
    }
}

#[test]
fn structural_and_container_markup_survives_long_lines() {
    for (before, after) in [
        ("# ", " ###"),
        ("", " \n====\n"),
        ("> **", "**"),
        ("- [x] **", "**"),
        ("[x] ", "\n"),
        ("1. ", "\n"),
    ] {
        check(&format!("{before}{}{after}", "body ".repeat(8200)));
    }
}

#[test]
fn edits_near_ends_change_distant_page_styles_without_stale_cache() {
    let mut index = BlockIndex::interactive(&format!("x**{}**", "y".repeat(46000)), false);
    let mut cache = InlineCache::with_capacity(5);
    for close in [true, false, true] {
        let pos = index.text_buffer().len_chars() - if close { 2 } else { 0 };
        let tree = cache.parse_tree(&index, 8);
        assert_eq!(!tree.nodes.is_empty(), close);
        let map = DisplayMap::build_cached(&mut cache, &index, 8, Reveal::NONE, 0);
        assert_eq!(
            map.entries().iter().any(
                |e| matches!(e.kind,DisplayKind::Text{styles} if styles.contains(StyleSet::STRONG))
            ),
            close
        );
        if close {
            index.apply_edit(pos..pos + 2, "");
        } else {
            index.apply_edit(pos..pos, "**");
        }
    }
    let mut plain = BlockIndex::interactive(&"a".repeat(48000), false);
    plain.apply_edit(15000..15000, "**word**");
    assert!(!projection(&plain, Reveal::NONE).visible.contains('*'));
    assert_eq!(plain.text_buffer().to_string().matches("**").count(), 2);
}

#[test]
fn escapes_and_nested_markup_agree_with_whole_document_parsing() {
    check(&format!(r"{}\!{}", "a".repeat(2047), "b".repeat(35000)));
    let parts = [
        r"\! ",
        " **b** ",
        " [*x*][id] ",
        " `[x]` ",
        " $a+b$ ",
        "🙂 ",
        " [![alt][id]](target) ",
        " _em_ ",
        "한글",
        " ~~word~~ ",
        " [x] ",
        "e\u{301}",
    ];
    for seed in 1..=6u32 {
        let mut random = seed;
        let mut s = String::from("**start ");
        for _ in 0..460 {
            random = random.wrapping_mul(1664525).wrapping_add(1013904223);
            s.push_str(parts[random as usize % parts.len()]);
            s.push_str(&"x".repeat(48 + (random >> 25) as usize));
        }
        s.push_str(" end**\n\n[id]: <./a b.png> \"title\"\n");
        check(&s);
    }
}

#[test]
fn typing_at_start_of_large_plain_text_stays_local_until_markup_appears() {
    let mut index = BlockIndex::interactive(&"a".repeat(60000), false);
    index.apply_edit(0..0, "한");
    assert_eq!(index.last_reparse_range().unwrap().len(), 1);
    index.apply_edit(0..1, "# ");
    assert!(index.last_reparse_range().unwrap().len() > 1);
    assert_eq!(
        index.blocks()[0].semantic_leaf(),
        kern_core::BlockKind::AtxHeading(1)
    );
}

#[test]
fn table_body_pages_keep_cell_markers_separate_from_the_delimiter() {
    let rows = "| **one** | `a+b` |\n| next | [final](dest) |\n".repeat(830);
    check(&format!("| `AB` | C |\n| :--- | ---: |\n{rows}"));
}

#[test]
fn editor_code_pipe_extension_never_contaminates_the_strict_gfm_cache() {
    use kern_core::{BlockKind, InlineKind};
    let raw = "| A | B |\n| --- | --- |\n| `a|b` | **strong** |\n";
    let standard = BlockIndex::new(raw);
    let editor = BlockIndex::interactive(raw, false);
    let mut cache = InlineCache::with_capacity(4);
    for (index, expected) in [
        (&standard, false),
        (&editor, true),
        (&standard, false),
        (&editor, true),
    ] {
        let parsed = cache.parse_tree(index, 0);
        assert_eq!(*parsed, index.parse_inline_tree(0));
        assert_eq!(parsed.spans, index.parse_inlines(0));
        assert_eq!(
            parsed.nodes.iter().any(|n| n.kind == InlineKind::Code),
            expected
        );
    }
    let heading = "| `a|b` | B |\n| --- | --- |\n";
    assert_eq!(
        BlockIndex::interactive(heading, false).blocks()[0].leaf,
        BlockKind::Table
    );
    assert_ne!(BlockIndex::new(heading).blocks()[0].leaf, BlockKind::Table);
}

#[test]
fn hard_breaks_stay_atomic_at_layout_page_boundaries() {
    for n in 2042..=2049 {
        for marker in ["<br>", "<BR />", "  \n", "\\\n", "\\\\\n", "\t\r\n"] {
            check(&format!("{}{}{}", "a".repeat(n), marker, "b".repeat(33000)));
        }
    }
}

#[test]
fn breaks_on_long_context_lines_keep_their_literal_and_revealed_forms() {
    for n in [2043, 2044, 2045, 2046, 2047, 2048] {
        for marker in [
            "\\<br>",
            "\\\\<br>",
            "\\\\\\\n",
            "\x60word  \n",
            "<br    />",
        ] {
            check(&format!("{}{}{}", "a".repeat(n), marker, "b".repeat(34000)));
        }
        let after = format!("{}<br>{}", "a".repeat(n), "b".repeat(35000));
        let paged = BlockIndex::interactive(&after, false);
        let mut cache = InlineCache::with_capacity(1);
        for i in 0..paged.blocks().len() - 1 {
            let map =
                DisplayMap::build_cached_with_tasks(&mut cache, &paged, i, Reveal::NONE, 0, true);
            assert!(
                !map.lines().last().unwrap().source.is_empty(),
                "extra continuation row at page {i}, n={n}"
            );
        }
    }
    for marker in [
        format!("{}\n", " ".repeat(5000)),
        format!("<br{}>", " ".repeat(5000)),
        format!("{}  \n", "word".repeat(11000)),
    ] {
        check(&format!(
            "\x60{}{}{}",
            "a".repeat(2042),
            marker,
            "b".repeat(35000)
        ));
    }
}
