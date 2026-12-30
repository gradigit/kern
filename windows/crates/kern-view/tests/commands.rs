//! The wider command surface: select-all, word delete, indent/outdent,
//! clipboard flavors and composition policy, plus document-boundary policy.

mod common;

use common::{assert_valid, state};
use kern_view::{Caret, Command, Composition, CopyFlavor, Motion, Selection};

#[test]
fn select_all_covers_the_document() {
    let mut state = state("one two\n\nthree");
    state.apply(Command::Move(Motion::Down));
    state.apply(Command::SelectAll);
    assert_eq!(state.selection().range(), 0..state.byte_len());
    assert_eq!(state.caret().offset, state.byte_len());
    state.apply(Command::Backspace);
    assert_eq!(state.text(), "");
    state.apply(Command::Undo);
    assert_eq!(state.text(), "one two\n\nthree");
}

#[test]
fn word_delete_removes_whole_words() {
    let mut state = state("alpha beta gamma");
    state.set_caret(Caret::before(16)); // end of "gamma"
    state.apply(Command::DeleteWordBackward);
    assert_eq!(state.text(), "alpha beta ");
    state.apply(Command::DeleteWordBackward);
    assert_eq!(state.text(), "alpha ");
    state.set_caret(Caret::before(0));
    state.apply(Command::DeleteWordForward);
    assert_eq!(state.text(), "", "the word and its trailing separator");
    assert_valid(&state);
}

#[test]
fn word_delete_deletes_the_selection_first() {
    let mut state = state("alpha beta gamma");
    state.set_selection(Selection::new(Caret::before(0), Caret::before(5)));
    state.apply(Command::DeleteWordForward);
    assert_eq!(state.text(), " beta gamma");
}

#[test]
fn indent_and_outdent_change_the_caret_line() {
    let mut state = state("one\n  two\nthree\n");
    state.set_caret(Caret::before(6)); // at 't' of "two"
    state.apply(Command::Indent);
    assert_eq!(state.text(), "one\n      two\nthree\n");
    state.apply(Command::Outdent);
    assert_eq!(state.text(), "one\n  two\nthree\n");

    state.set_caret(Caret::before(0));
    state.apply(Command::Outdent);
    assert_eq!(
        state.text(),
        "one\n  two\nthree\n",
        "no leading spaces: no-op"
    );
    assert_valid(&state);
}

#[test]
fn copy_flavors_agree_with_source_and_display() {
    let mut state = state("a *em* b\n");
    // The head at 8 is outside the emphasis, so its markers stay hidden.
    state.set_selection(Selection::new(Caret::before(0), Caret::before(8)));
    assert_eq!(state.copy_text(CopyFlavor::Markdown), "a *em* b");
    assert_eq!(state.copy_text(CopyFlavor::Plain), "a em b");
    assert_eq!(state.selected_source(), "a *em* b");
    assert_eq!(state.selected_display_text(), "a em b");

    // Multibyte and astral text slice by UTF-16 units.
    let mut multibyte = common::state("é中🙂 x\n");
    multibyte.set_selection(Selection::new(Caret::before(0), Caret::before(11)));
    assert_eq!(multibyte.copy_text(CopyFlavor::Plain), "é中🙂 x");
}

#[test]
fn selection_covering_a_hidden_run_uses_its_ends_affinity() {
    // A reference definition is never revealed: all of it is hidden source,
    // its line break included, so the hidden span is the first 12 bytes.
    let text = "[ref]: /url\nnext\n";
    let hidden_end = 12;
    assert_eq!(&text[..hidden_end], "[ref]: /url\n");
    let mut state = state(text);
    state.set_selection(Selection::new(Caret::before(0), Caret::after(hidden_end)));
    assert_eq!(state.selection().range(), 0..hidden_end);
    assert_eq!(state.copy_text(CopyFlavor::Markdown), text[..hidden_end]);
    assert_eq!(state.copy_text(CopyFlavor::Plain), "");

    // Reversed selection: same range.
    state.set_selection(Selection::new(Caret::after(hidden_end), Caret::before(0)));
    assert_eq!(state.selection().range(), 0..hidden_end);
}

#[test]
fn composition_is_stored_and_cleared_by_edits() {
    let mut state = state("ab");
    state.set_caret(Caret::before(1));
    let outcome = state.apply(Command::SetComposition(Some(Composition {
        range: 1..1,
        text: "に".to_string(),
    })));
    assert!(outcome.composition_changed && outcome.needs_repaint());
    assert_eq!(state.composition().unwrap().text, "に");

    // A motion keeps it, an edit clears it.
    state.apply(Command::Move(Motion::Left));
    assert!(state.composition().is_some());
    let outcome = state.apply(Command::Insert("x".to_string()));
    assert!(
        state.composition().is_none(),
        "an edit clears the composition"
    );
    assert!(outcome.composition_changed);

    state.apply(Command::SetComposition(Some(Composition {
        range: 0..0,
        text: "か".to_string(),
    })));
    let outcome = state.apply(Command::SetComposition(None));
    assert!(outcome.composition_changed);
    assert!(state.composition().is_none(), "the shell can clear it");
}

#[test]
fn document_end_is_after_a_trailing_hidden_marker() {
    let text = "x *em*";
    let mut state = state(text);
    // `Before` at a hidden run normalizes to the run's start.
    state.set_caret(Caret::before(text.len()));
    assert_eq!(state.caret().offset, 5);
    // DocumentEnd asks for the true end, after the marker.
    state.apply(Command::Move(Motion::DocumentEnd));
    assert_eq!(state.caret().offset, text.len());
    state.apply(Command::Insert("!".to_string()));
    assert_eq!(state.text(), "x *em*!");
}

#[test]
fn retained_definitions_follow_edits_above_them() {
    // A retained definition map rebased by an edit before the definition must
    // hide the definition at its new position, not the old one.
    let text = "intro\n\n[a]: /url\n\nuse [a] here\n";
    let mut state = state(text);
    state.set_caret(Caret::before(0));
    state.apply(Command::Insert("a new first line\n".to_string()));
    common::assert_layout_is_fresh(&state);
    let definition = state
        .index()
        .blocks()
        .iter()
        .position(|block| block.leaf == kern_core::BlockKind::ReferenceDefinition)
        .expect("the fixture keeps a definition block");
    let range = state.index().block_byte_range(definition).unwrap();
    let layout = state.layout();
    let map = layout.block_display_map(definition).expect("a display map");
    assert_eq!(map.block(), range);
    assert_eq!(
        map.display().start,
        map.display().end,
        "a definition-only block is fully hidden"
    );

    // Editing exactly at the definition's boundary gives up the rebase and
    // still produces the same layout.
    let at = range.start;
    state.set_caret(Caret::before(at));
    state.apply(Command::Insert("x".to_string()));
    common::assert_layout_is_fresh(&state);
    assert_valid(&state);
}

#[test]
fn claimed_block_edit_does_not_rebuild_the_definition_map() {
    // A heading is a block with block-level claims (its `#` markers), and the
    // document has a definition: editing the heading must stay on the retained
    // definitions map instead of rebuilding it with a full-document parse.
    let mut state = state("[a]: /url\n\n# heading [a]\n\n> quote [a]\n");
    // The construction warmed the definitions cache.
    assert!(state.index().cached_definitions().is_some());
    let heading = state.index().block_byte_range(1).unwrap().start;
    state.set_caret(Caret::before(heading + 5));
    state.apply(Command::Insert("X".to_string()));
    assert!(
        state.text().contains("# heaXding [a]"),
        "text after insert: {:?} (caret {:?})",
        state.text(),
        state.caret()
    );
    assert!(
        state.index().cached_definitions().is_none(),
        "a claimed-block edit rebuilt the whole definition map"
    );
    assert_valid(&state);

    // The retained map still resolves references: the quote's `[a]` link is
    // decorated from it.
    let quote = state.index().blocks()[2].range.start;
    state.set_caret(Caret::before(quote + 2));
    state.apply(Command::Move(Motion::Right));
    assert_valid(&state);

    // Control: an edit inside the definition does rebuild the map, so the
    // probe above is not vacuous.
    let definition = state
        .index()
        .blocks()
        .iter()
        .position(|block| block.leaf == kern_core::BlockKind::ReferenceDefinition)
        .expect("a definition block");
    let at = state.index().block_byte_range(definition).unwrap().start + 2;
    state.set_caret(Caret::before(at));
    state.apply(Command::Insert("y".to_string()));
    assert!(
        state.index().cached_definitions().is_some(),
        "a definition edit must rebuild the map"
    );
}

#[test]
fn brackets_and_line_breaks_far_from_definitions_reuse_the_map_even_on_undo() {
    for command in [
        Command::Insert("[".to_string()),
        Command::Insert("]".to_string()),
        Command::Insert(":".to_string()),
        Command::Enter,
        Command::Insert("\n\n".to_string()),
        Command::Insert("한글 [a]".to_string()),
    ] {
        for source in [
            "alpha beta\n\nsee [a]\n\n[a]: /url\n",
            "[a]: /url\n\nalpha beta\n\nsee [a]\n",
        ] {
            let mut state = state(source);
            state.set_caret(Caret::before(source.find("beta").unwrap()));
            for step in [command.clone(), Command::Undo, Command::Redo] {
                state.apply(step);
                assert!(
                    state.index().cached_definitions().is_none(),
                    "{command:?} {:?}",
                    state.text()
                );
                common::assert_layout_is_fresh(&state);
                assert_valid(&state);
            }
        }
    }
}

/// F-TR-006: opening a document with no definition marker must not force the
/// full-document definition parse the engine's fast path skips.
#[test]
fn opening_a_marker_free_document_does_not_build_definitions() {
    let state = state("plain text with no definition marker\n");
    assert!(
        state.index().cached_definitions().is_none(),
        "the view built a definition map for a marker-free document"
    );
    assert_valid(&state);
}

/// F-AR-001 through the view: an edit that kills a multi-line definition must
/// stop hiding it (the definitions stamp derives from the map, not a `]:`
/// per-block heuristic).
#[test]
fn an_edit_that_kills_a_multiline_definition_stops_hiding_it() {
    let mut state = state("[a\nup\n]: /two\n\nrest text here\n");
    assert_eq!(state.index().definitions().spans().len(), 1);
    state.set_caret(Caret::before(0));
    state.apply(Command::Insert("x".to_string()));
    assert!(state.index().definitions().spans().is_empty());
    common::assert_layout_is_fresh(&state);
    assert_valid(&state);
}

/// F-AR-005 / F-RR-002: a state built from an index that already has an edit
/// matches a fresh layout (the engine must not re-apply the prior edit).
#[test]
fn state_constructed_from_an_edited_index_matches_a_fresh_layout() {
    let mut index = kern_view::BlockIndex::new("intro\n\n[a]: /url\n\nuse [a]\n");
    index.apply_edit(0..0, "X\n\n");
    let state =
        kern_view::EditorState::new(index, 40.0, 200.0, kern_view::MockMetrics::monospace());
    common::assert_layout_is_fresh(&state);
    assert_valid(&state);
}

#[test]
fn a_gap_caret_acts_on_the_line_it_is_painted_on() {
    // A caret on a blank line is painted at the end of the previous block's
    // last line, and Join/Enter follow that painting.
    let mut state = state("a\n\nb\n");
    state.set_caret(Caret::before(2));
    state.apply(Command::Join);
    assert_eq!(state.text(), "a\nb\n");

    // Enter in the gap after a code block uses the code policy (one break).
    let mut code = common::state("```\nx\n```\n\npara\n");
    let gap = code.index().block_byte_range(0).unwrap().end;
    code.set_caret(Caret::after(gap));
    code.apply(Command::Enter);
    assert_eq!(code.text(), "```\nx\n```\n\n\npara\n");
}

#[test]
fn inline_formatting_preserves_direction_unicode_and_history() {
    use kern_view::InlineFormat::*;
    for (format, marker) in [(Bold, "**"), (Italic, "*"), (Strike, "~~"), (Code, "`")] {
        for backwards in [false, true] {
            let mut editor = state("a 한🙂 b");
            let start = Caret::before(2);
            let end = Caret::before(2 + "한🙂".len());
            if backwards {
                editor.set_selection_ends(end, start);
            } else {
                editor.set_selection_ends(start, end);
            }
            let initial = editor.selection();
            editor.apply(Command::ToggleFormat(format));
            assert_eq!(editor.text(), format!("a {marker}한🙂{marker} b"));
            assert_eq!(editor.selected_source(), "한🙂");
            let formatted = editor.selection();
            assert_eq!(formatted.head.offset < formatted.anchor.offset, backwards);
            editor.apply(Command::Undo);
            assert_eq!(editor.text(), "a 한🙂 b");
            assert_eq!(editor.selection(), initial);
            editor.apply(Command::Redo);
            assert_eq!(editor.selection(), formatted);
            editor.apply(Command::ToggleFormat(format));
            assert_eq!(editor.text(), "a 한🙂 b");
            assert_valid(&editor);
        }
    }
}

#[test]
fn formatting_at_the_caret_and_literal_backticks_round_trip() {
    use kern_view::InlineFormat::*;
    let mut editor = state("");
    editor.apply(Command::ToggleFormat(Bold));
    assert_eq!(editor.caret().offset, 2);
    editor.apply(Command::Insert("hello".into()));
    assert_eq!(editor.text(), "**hello**");
    editor.apply(Command::ToggleFormat(Bold));
    assert_eq!(editor.text(), "hello");
    assert_eq!(editor.caret().offset, 5);

    let mut editor = state("`x`");
    editor.apply(Command::SelectAll);
    editor.apply(Command::ToggleFormat(Code));
    assert_eq!(editor.text(), "x");
    let mut editor = state("x`y`");
    editor.apply(Command::SelectAll);
    editor.apply(Command::ToggleFormat(Code));
    assert_eq!(editor.text(), "`` x`y` ``");
    editor.apply(Command::ToggleFormat(Code));
    assert_eq!(editor.text(), "x`y`");
}

#[test]
fn enter_continues_real_list_and_quote_prefixes_without_copying_checked_state() {
    for (source, expected) in [
        ("- alpha", "- alpha\n- "),
        ("+ [x] 한글🙂", "+ [x] 한글🙂\n+ [ ] "),
        ("* [X] done", "* [X] done\n* [ ] "),
        ("09) plan", "09) plan\n10) "),
        ("2. [X] check", "2. [X] check\n3. [ ] "),
        ("> quote", "> quote\n> "),
        ("> > deep", "> > deep\n> > "),
        ("> - [x] done", "> - [x] done\n> - [ ] "),
        ("- parent\n  + nested", "- parent\n  + nested\n  + "),
        ("- - nested", "- - nested\n  - "),
        ("- ", ""),
        ("- [ ] ", ""),
        ("> - [ ] ", "> "),
        ("> ", ""),
        ("- item\n- ", "- item\n"),
        ("plain - text", "plain - text\n\n"),
        ("1.2 decimal", "1.2 decimal\n\n"),
        ("---", "---\n\n"),
        ("\t- code", "\t- code\n"),
        ("  \t> # 제목", "  \t> # 제목\n"),
        ("-\t\t- code", "-\t\t- code\n"),
        ("-\t- nested", "-\t- nested\n \t- "),
        ("-\tparent\n\t+ nested", "-\tparent\n\t+ nested\n\t+ "),
        (">\t-\t[x] 완료", ">\t-\t[x] 완료\n>\t-\t[ ] "),
        ("1.\t2.\tplan", "1.\t2.\tplan\n  \t3.\t"),
        ("    - code", "    - code\n"),
        ("~~~\n- [x] code", "~~~\n- [x] code\n"),
    ] {
        let mut editor = state(source);
        editor.apply(Command::Move(Motion::DocumentEnd));
        let before = editor.selection();
        editor.apply(Command::Enter);
        assert_eq!(editor.text(), expected, "{source:?}");
        assert_eq!(editor.caret().offset, expected.len(), "{source:?}");
        assert_valid(&editor);
        editor.apply(Command::Undo);
        assert_eq!(editor.text(), source);
        assert_eq!(editor.selection(), before);
        editor.apply(Command::Redo);
        assert_eq!(editor.text(), expected);
        assert_valid(&editor);
    }
}

#[test]
fn enter_splits_the_item_body_and_can_exit_the_new_empty_marker() {
    let mut editor = state("1. beforeafter");
    editor.set_caret(Caret::before("1. before".len()));
    editor.apply(Command::Enter);
    assert_eq!(editor.text(), "1. before\n2. after");
    assert_eq!(editor.caret().offset, "1. before\n2. ".len());
    editor.apply(Command::Move(Motion::DocumentEnd));
    editor.apply(Command::Enter);
    assert_eq!(editor.text(), "1. before\n2. after\n3. ");
    editor.apply(Command::Enter);
    assert_eq!(editor.text(), "1. before\n2. after\n");
}

#[test]
fn indent_respects_selected_lines_unicode_endpoints_and_history() {
    let source = "intro\n한글\r\n🙂ab\nend";
    for reverse in [true, false] {
        let mut editor = state(source);
        let start = Caret::before("intro\n".len());
        let end = Caret::after(source.find("end").unwrap());
        editor.set_selection(if reverse {
            Selection::new(end, start)
        } else {
            Selection::new(start, end)
        });
        let before = editor.selection();
        editor.apply(Command::Indent);
        assert_eq!(editor.text(), "intro\n    한글\r\n    🙂ab\nend");
        assert_eq!(editor.selection().range(), start.offset + 4..end.offset + 8);
        assert_eq!(
            editor.selection().anchor.offset > editor.selection().head.offset,
            reverse
        );
        assert_valid(&editor);
        let indented = editor.selection();
        editor.apply(Command::Undo);
        assert_eq!(editor.text(), source);
        assert_eq!(editor.selection(), before);
        editor.apply(Command::Redo);
        assert_eq!(editor.selection(), indented);
        editor.apply(Command::Outdent);
        assert_eq!(editor.text(), source);
        assert_eq!(editor.selection(), before);
        assert_valid(&editor);
    }
    let mut editor = state("\tfirst\n  second\nthird");
    editor.apply(Command::SelectAll);
    editor.apply(Command::Outdent);
    assert_eq!(editor.text(), "first\nsecond\nthird");
    assert_eq!(editor.selection().range(), 0..editor.byte_len());
}

#[test]
fn arbitrary_source_bytes_cannot_be_toggled_as_tasks() {
    let mut editor = state("not [x] a task\n\n- [ ] real\n");
    let original = editor.text();
    for offset in [0, 5, original.find("[ ]").unwrap(), usize::MAX] {
        editor.apply(Command::ToggleTask(offset));
        assert_eq!(editor.text(), original);
    }
}
