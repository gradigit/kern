//! Editor pages must never add/remove physical lines or expose invalid carets.
use kern_core::{Block, BlockIndex, BlockKind};
use kern_shell::{App, Event, TabbedMetrics};
use kern_view::{Caret, Command, EditorState, MockMetrics, Motion};
use std::ops::Range;

type Editor = EditorState<TabbedMetrics<MockMetrics>>;
fn editor(text: &str) -> Editor {
    Editor::new_configured(
        BlockIndex::interactive(text, false),
        460.,
        260.,
        TabbedMetrics::new(MockMetrics::monospace(), 4).with_document_layout(),
        None,
        false,
    )
}

// The live index may keep old boundaries on safe edits. Comparing ranges
// of contiguous pages still requires every construct and source byte to agree.
fn blocks(input: &[Block]) -> Vec<(BlockKind, Range<usize>)> {
    let mut out: Vec<(BlockKind, Range<usize>)> = vec![];
    for b in input {
        if let Some((kind, range)) = out.last_mut() {
            if kind.is_page() && *kind == b.leaf && range.end == b.range.start {
                range.end = b.range.end;
                continue;
            }
        }
        out.push((b.leaf, b.range.clone()));
    }
    out
}

fn check_index(index: &BlockIndex) {
    let buffer = index.text_buffer();
    let mut ids = std::collections::HashSet::new();
    for b in index.blocks() {
        assert!(ids.insert(b.id), "duplicate block id {}", b.id);
        let source = buffer.slice(b.range.clone());
        assert!(!source.is_empty());
        assert_eq!(b.physical_lines(), source.split_inclusive('\n').count());
        if b.leaf.is_page() {
            for pos in [b.range.start, b.range.end] {
                let byte = buffer.char_to_byte(pos);
                assert_eq!(
                    buffer.grapheme_boundary(byte, true, true),
                    byte,
                    "page at {pos}"
                );
            }
        }
        let hash = source.bytes().fold(0xcbf29ce484222325u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
        });
        assert_eq!(b.content_hash, hash);
    }
    assert_eq!(blocks(index.blocks()), blocks(&index.full_parse()));
}

#[test]
fn giant_unicode_lines_keep_graphemes_across_page_edges_and_copy_exactly() {
    let original = format!("{}{}", "a".repeat(2047), "👩🏽‍💻한글e\u{301}🇰🇷".repeat(5200));
    assert_eq!(BlockIndex::new(&original).blocks().len(), 1);
    let mut state = editor(&original);
    let first = state.index().block_byte_range(0).unwrap().end;
    assert_eq!(first, 2047 + "👩🏽‍💻".len());
    assert!(state.index().blocks().len() > 16);
    assert!(state.resident_blocks() < 12);
    for mode in [false, true, false] {
        state.set_source_mode(mode);
        check_index(state.index());
        state.apply(Command::SelectAll);
        assert_eq!(state.selected_display_text(), original);
        for at in [
            first,
            state.index().block_byte_range(7).unwrap().end,
            original.len(),
        ] {
            state.set_caret(Caret::before(at));
            assert_eq!(state.caret().offset, at);
            let prev = state
                .index()
                .text_buffer()
                .grapheme_boundary(at, false, false);
            state.apply(Command::Backspace);
            let mut expected = original.clone();
            expected.replace_range(prev..at, "");
            assert_eq!(state.text(), expected);
            state.assert_invariants();
            state.apply(Command::Undo);
            assert_eq!(state.text(), original);
            state.assert_invariants();
        }
        state.apply(Command::Move(Motion::DocumentStart));
        state.apply(Command::Move(Motion::HardLineEnd));
        assert_eq!(state.caret().offset, original.len());
        state.assert_invariants();
    }
}

#[test]
fn very_long_paste_and_local_edits_use_the_app_projection() {
    for mode in [false, true] {
        let mut app = App::new(
            TabbedMetrics::new(MockMetrics::monospace(), 4).with_document_layout(),
            580.,
            300.,
        );
        app.state_mut().set_source_mode(mode);
        let data = "x".repeat(1 << 20);
        app.state_mut().apply(Command::InsertPaste(data.clone()));
        assert!(app.state().index().blocks().len() >= 256);
        assert!(app.state().resident_blocks() < 12);
        let at = data.len() / 2;
        assert_eq!(app.state().word_range_at(at), 0..data.len());
        assert_eq!(app.state().line_range_at(at), 0..data.len());
        app.state_mut().apply(Command::Move(Motion::WordLeft));
        assert_eq!(app.state().caret().offset, 0);
        app.state_mut().apply(Command::Move(Motion::WordRight));
        assert_eq!(app.state().caret().offset, data.len());
        app.state_mut().set_caret(Caret::before(at));
        app.handle(Event::Text("한글".into()));
        assert_eq!(app.state().index().last_reparse_range().unwrap().len(), 1);
        app.state().assert_invariants();
        assert!(app.is_dirty());
        app.state_mut().apply(Command::Undo);
        assert_eq!(app.text(), data);
        app.state_mut().apply(Command::Undo);
        assert_eq!(app.text(), "");
        app.state_mut().apply(Command::Redo);
        app.state().assert_invariants();
        assert_eq!(app.text(), data);
    }
}

#[test]
fn ordinary_fence_body_edits_are_local_and_fence_boundaries_rescan() {
    for marker in ["```", "~~~"] {
        let original = format!(
            "# Before\n\n{marker}rust\n{}{marker}\n\n## After\n",
            "let x = 1;\n".repeat(9000)
        );
        let mut index = BlockIndex::interactive(&original, false);
        check_index(&index);
        assert_eq!(
            index.blocks().last().unwrap().leaf,
            BlockKind::AtxHeading(2)
        );
        let pos = original.match_indices("let x").nth(5000).unwrap().0;
        index.apply_edit(pos + 4..pos + 5, "longer_name");
        assert_eq!(index.last_reparse_range().unwrap().len(), 1);
        check_index(&index);
        index.apply_edit(pos..pos + "let longer_name = 1;".len(), marker);
        assert!(index.last_reparse_range().unwrap().len() > 1);
        check_index(&index);
        index.apply_edit(pos..pos + 3, "let x = 1;");
        check_index(&index);
        assert_eq!(index.text_buffer().to_string(), original);
        index.apply_edit(0..original.len() - 12, "done\n");
        check_index(&index);
    }
}

#[test]
fn threshold_crossing_and_structural_edits_restore_markdown() {
    let mut index = BlockIndex::interactive(&format!("{} **bold**", "x".repeat(32767)), false);
    assert!(index.blocks()[0].leaf.is_page());
    index.apply_edit(1020..1050, "");
    check_index(&index);
    assert_eq!(index.blocks().len(), 1);
    assert_eq!(index.blocks()[0].leaf, BlockKind::Paragraph);
    assert!(!index.parse_inline_tree(0).nodes.is_empty());
    index.apply_edit(128..128, &"x".repeat(4096));
    check_index(&index);
    assert!(index.blocks()[0].leaf.is_page());
    index.apply_edit(12000..12000, "\n\n# split\n\n");
    check_index(&index);
    assert_eq!(index.blocks().len(), 3);
    assert_eq!(index.blocks()[1].leaf, BlockKind::AtxHeading(1));
}

#[test]
fn source_view_pages_preserve_crlf_and_external_heading_changes() {
    let original = format!("{}\r\n\r\n# End\r\n", "a".repeat(65536));
    let mut source = BlockIndex::interactive(&original, true);
    check_index(&source);
    for (pos, text) in [
        (8191, "e\u{301}"),
        (2048, "\r\n"),
        (0, "🦀"),
        (36000, "\n\n"),
    ] {
        source.apply_edit(pos..pos, text);
        check_index(&source);
        check_index(&source.reindexed(false));
    }
}

#[test]
fn generated_edits_in_packed_source_reconstruct_the_literal_document() {
    let mut model = "한a\r\n\r\n👩🏽‍💻 abcdefg\n".repeat(3000);
    let mut index = BlockIndex::interactive(&model, true);
    assert!(index.blocks().len() * 50 < index.text_buffer().len_lines());
    let mut seed = 45u32;
    for n in 0..76 {
        let mut random = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            seed as usize
        };
        let length = index.text_buffer().len_chars();
        let start = match n % 7 {
            0 => 0,
            1 => length,
            2 => index.blocks()[random() % index.blocks().len()].range.start,
            _ => random() % (length + 1),
        };
        let end = (start
            + match n % 5 {
                0 => random() % 12000,
                1 => 0,
                _ => random() % 8,
            })
        .min(length);
        let insertion = match n % 6 {
            0 => "🙂\r\n한\n".repeat(930),
            1 => "## Heading\n\n> ".to_owned(),
            2 => "\n".into(),
            3 => "\u{301}👩🏽‍💻".into(),
            4 => "abc".into(),
            _ => String::new(),
        };
        let buffer = index.text_buffer();
        model.replace_range(
            buffer.char_to_byte(start)..buffer.char_to_byte(end),
            &insertion,
        );
        index.apply_edit(start..end, &insertion);
        assert!(index.text_buffer().eq_str(&model));
        check_index(&index);
        let mut cursor = 0;
        for b in index.blocks() {
            assert_eq!(b.range.start, cursor);
            cursor = b.range.end;
        }
        assert_eq!(cursor, index.text_buffer().len_chars());
    }
}

#[test]
fn mode_cache_shares_the_revision_and_expires_on_edits_or_reconfiguration() {
    let original = format!(
        "{}[label]: https://example.org\n\nEnd",
        "word [abc][label] **bold**\n\n".repeat(1580)
    );
    let mut state = editor(&original);
    let tail = original.len() - 2;
    state.set_caret(Caret::before(tail));
    let rendered = state.index().blocks().as_ptr();
    state.set_source_mode(true);
    let literal = state.index().blocks().as_ptr();
    assert!(state.index().blocks().len() < 100);
    for _ in 0..4 {
        state.set_width(850.);
        state.set_readable_width(Some(620.));
        state.set_source_mode(false);
        assert_eq!(state.index().blocks().as_ptr(), rendered);
        state.assert_invariants();
        assert_eq!(state.caret().offset, tail);
        state.set_width(535.);
        state.set_source_mode(true);
        assert_eq!(state.index().blocks().as_ptr(), literal);
        state.assert_invariants();
    }
    state.apply(Command::Insert("edit\n".into()));
    state.set_source_mode(false);
    assert!(state.text().ends_with("Eedit\nnd"));
    state.assert_invariants();
    state.set_metrics(TabbedMetrics::new(MockMetrics::monospace(), 8).with_document_layout());
    state.set_source_mode(true);
    assert_eq!(state.index().revision(), 1);
    assert!(state.text().ends_with("Eedit\nnd"));
    state.apply(Command::Undo);
    state.set_source_mode(false);
    assert_eq!(state.text(), original);
    state.assert_invariants();
    state.apply(Command::Redo);
    state.set_source_mode(true);
    assert!(state.text().ends_with("Eedit\nnd"));
    state.assert_invariants();
}

#[test]
fn large_markup_stays_editable_and_copies_like_the_unpaged_document() {
    let body = "안녕 ".repeat(13000);
    let title = format!("prefix {}suffix", "abc ".repeat(9600));
    let doc = format!("# **{title}** ###\n\n{body}**bold [label](https://example.org)**\n\nAfter");
    let mut state = editor(&doc);
    let outline = kern_shell::outline_items(state.index());
    assert_eq!(outline.len(), 1);
    assert_eq!(outline[0].text, title);
    assert_eq!(outline[0].source, 4);
    assert_eq!(state.layout().block_base_style(1).unwrap().heading, 1);
    state.apply(Command::SelectAll);
    let plain = state.selected_display_text();
    assert_eq!(plain, format!("{title}\n\n{body}bold label\n\nAfter"));
    assert_eq!(state.selected_source(), doc);
    state.set_caret(Caret::before(doc.find("label").unwrap() + 2));
    assert_eq!(state.link_at(state.caret().offset).unwrap().text, "label");
    state.apply(Command::Insert("new".into()));
    assert_eq!(
        state.link_at(state.caret().offset).unwrap().text,
        "lanewbel"
    );
    state.apply(Command::Undo);
    assert_eq!(state.text(), doc);
    state.set_source_mode(true);
    state.apply(Command::SelectAll);
    assert_eq!(state.selected_display_text(), doc);
    state.set_source_mode(false);
    state.assert_invariants();
}

#[test]
fn hybrid_reveals_the_other_end_of_a_very_long_inline_node() {
    let doc = format!("**{}** rest", "alpha ".repeat(8200) + "end");
    let mut state = editor(&doc);
    state.set_reveal_syntax(true);
    state.set_caret(Caret::before(6200));
    state.scroll_to(0.);
    assert!(state
        .layout()
        .block_display_map(0)
        .unwrap()
        .display_text()
        .starts_with("**"));
    state.set_caret(Caret::before(doc.len()));
    state.scroll_to(0.);
    assert!(!state
        .layout()
        .block_display_map(0)
        .unwrap()
        .display_text()
        .starts_with('*'));
    state.set_caret(Caret::before(9000));
    state.scroll_to(0.);
    assert!(state
        .layout()
        .block_display_map(0)
        .unwrap()
        .display_text()
        .starts_with("**"));
}

#[test]
fn fences_reparse_splits_and_joins_only_when_a_closer_can_change() {
    let original = format!("```js\n{}```\n\nAfter", "let x = 'safe';\r\n".repeat(5000));
    let mut index = BlockIndex::interactive(&original, false);
    let pos = original.match_indices("safe").nth(1400).unwrap().0;
    for insertion in ["\n", "\r\n", "\nlet y = 'ok';\n", "ab\ncd\nef\n"] {
        index.apply_edit(pos..pos, insertion);
        assert_eq!(index.last_reparse_range().unwrap().len(), 1);
        check_index(&index);
        index.apply_edit(pos..pos + insertion.len(), "");
        assert_eq!(index.last_reparse_range().unwrap().len(), 1);
        check_index(&index);
        assert_eq!(index.text_buffer().to_string(), original);
    }
    index.apply_edit(pos..pos, "\n  ```\n");
    assert!(index.last_reparse_range().unwrap().len() > 1);
    assert_eq!(
        index
            .blocks()
            .iter()
            .find(|b| b.ends_block())
            .unwrap()
            .range
            .end,
        pos + 7
    );
    check_index(&index);
}
