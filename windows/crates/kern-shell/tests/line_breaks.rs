//! Shift+Enter and the saved spellings of single line breaks in the Mac editor.
use kern_core::{BlockKind, DisplayKind, StyleSet};
use kern_shell::{App, Event, TabbedMetrics};
use kern_view::{Caret, Command, Key, KeyEvent, MockMetrics, Modifiers, Selection};

type Editor = App<TabbedMetrics<MockMetrics>>;

fn editor(raw: &str) -> Editor {
    App::from_text(
        TabbedMetrics::new(MockMetrics::monospace(), 4).with_document_layout(),
        raw,
        600.,
        480.,
    )
    .with_desktop()
}
fn caret(app: &mut Editor, at: usize) {
    app.state_mut().set_caret(Caret::before(at));
}
fn press(app: &mut Editor, key: Key, mods: Modifiers) {
    app.handle(Event::Key(KeyEvent::new(key).with(mods)));
    app.state().assert_invariants();
}
fn line_break(app: &mut Editor) {
    press(app, Key::Enter, Modifiers::SHIFT)
}
fn visible(raw: &str) -> String {
    let mut app = editor(raw);
    app.state_mut().apply(Command::SelectAll);
    app.state().selected_display_text()
}
fn history(app: &mut Editor, old: &str, before: Selection) {
    let text = app.text();
    let after = app.state().selection();
    app.state_mut().apply(Command::Undo);
    assert_eq!(app.text(), old, "undo {text:?}");
    assert_eq!(app.state().selection(), before);
    app.state_mut().apply(Command::Redo);
    assert_eq!(app.text(), text, "redo {text:?}");
    assert_eq!(app.state().selection(), after);
    app.state().assert_invariants();
}

#[test]
fn shift_enter_writes_a_hard_break_in_rendered_prose_and_one_lf_in_source_or_code() {
    for (raw, after) in [
        ("one한글", "one\\\n한글"),
        ("> one한글", "> one\\\n> 한글"),
        ("> > one한글", "> > one\\\n> > 한글"),
        ("~~~\none한글\n~~~", "~~~\none\n한글\n~~~"),
        ("one\\한글", "one\\\\\\\n한글"),
    ] {
        let mut app = editor(raw);
        let at = raw.find('한').unwrap();
        caret(&mut app, at);
        let before = app.state().selection();
        line_break(&mut app);
        assert_eq!(app.text(), after, "{raw:?}");
        assert_eq!(app.state().caret().offset, after.find('한').unwrap());
        history(&mut app, raw, before);
        if !raw.starts_with('~') {
            assert!(
                !app.paint_plan()
                    .lines
                    .iter()
                    .flat_map(|l| &l.runs)
                    .any(|r| r.text.contains('\\'))
                    || raw.contains('\\')
            );
        }
        let mut app = editor(raw);
        app.state_mut().set_source_mode(true);
        caret(&mut app, at);
        line_break(&mut app);
        assert_eq!(app.text(), raw.replace('한', "\n한"));
    }
    let mut app = editor("one");
    caret(&mut app, 3);
    line_break(&mut app);
    assert_eq!(app.text(), "one\\\n");
    assert_eq!(app.paint_plan().lines[0].runs[0].text, "one");
    app.handle(Event::Text("more".into()));
    assert_eq!(app.text(), "one\\\nmore");
}

#[test]
fn rendered_hard_breaks_map_to_a_single_deletable_unit() {
    for spelling in [
        "\\\n",
        "  \n",
        "\t\n",
        "\\\r\n",
        "<br>",
        "<br/>",
        "<BR />",
        "<bR  /  >",
    ] {
        let raw = format!("abc{spelling}한글");
        let mut app = editor(&raw);
        let end = 3 + spelling.len();
        assert_eq!(visible(&raw), "abc\n한글", "{raw:?}");
        assert_eq!(app.state().layout().line_count(), 2, "{raw:?}");
        caret(&mut app, 3);
        let y = app.state().caret_rect().unwrap().y;
        press(&mut app, Key::Right, Modifiers::NONE);
        assert_eq!(app.state().caret().offset, end, "Right in {raw:?}");
        assert!(app.state().caret_rect().unwrap().y > y, "{raw:?}");
        press(&mut app, Key::Left, Modifiers::NONE);
        assert_eq!(app.state().caret().offset, 3, "Left in {raw:?}");
        press(&mut app, Key::Delete, Modifiers::NONE);
        assert_eq!(app.text(), "abc한글", "Delete in {raw:?}");
        app.state_mut().apply(Command::Undo);
        caret(&mut app, end);
        let prior = app.state().selection();
        press(&mut app, Key::Backspace, Modifiers::NONE);
        assert_eq!(app.text(), "abc한글", "Backspace in {raw:?}");
        history(&mut app, &raw, prior);
    }
}

#[test]
fn line_breaks_in_a_list_keep_the_actual_parents_and_never_insert_another_marker() {
    for (first, indent) in [
        ("- word", "  "),
        ("- [x] word", "  "),
        ("[] word", "  "),
        ("[x] word", "  "),
        ("10. [x] word", "    "),
        ("1.\tword", "    "),
        ("-\tword", "    "),
        ("1. parent\n   - [ ] word", "     "),
        ("> - word", ">   "),
        ("> 10. word", ">     "),
        ("- > word", "  > "),
    ] {
        let mut app = editor(first);
        caret(&mut app, first.len());
        let before = app.state().selection();
        line_break(&mut app);
        let prefix = format!("{first}\n{indent}");
        assert_eq!(app.text(), prefix, "{first:?}");
        history(&mut app, first, before);
        app.handle(Event::Text("second".into()));
        line_break(&mut app);
        app.handle(Event::Text("third".into()));
        assert_eq!(
            app.text(),
            format!("{prefix}second\n{indent}third"),
            "{first:?}"
        );
        app.state().assert_invariants();
    }
}

#[test]
fn shift_enter_carries_end_styles_and_does_not_copy_a_link_or_checked_state() {
    for (raw, expected, style) in [
        (
            "- [ ] **bold**",
            "- [ ] **bold**\n  **more**",
            StyleSet::STRONG,
        ),
        (
            "- [x] _italic_",
            "- [x] _italic_\n  *more*",
            StyleSet::EMPHASIS,
        ),
        ("**bold**", "**bold**\\\n**more**", StyleSet::STRONG),
        ("~~done~~", "~~done~~\\\n~~more~~", StyleSet::STRIKETHROUGH),
        ("`code`", "`code`\\\n`more`", StyleSet::CODE),
        ("[link](path)", "[link](path)\\\nmore", StyleSet::EMPTY),
        ("- [x] done", "- [x] done\n  more", StyleSet::EMPTY),
    ] {
        let mut app = editor(raw);
        caret(&mut app, raw.len());
        line_break(&mut app);
        app.handle(Event::Text("more".into()));
        assert_eq!(app.text(), expected, "{raw:?}");
        let at = expected.find("more").unwrap();
        let layout = app.state().layout();
        let map = layout
            .block_display_map(layout.block_at_source(at).unwrap())
            .unwrap();
        let entry = &map.entries()[map.entry_at_source(at).unwrap()];
        assert!(
            matches!(entry.kind,DisplayKind::Text{styles} if styles==style),
            "{raw:?}, {:?}",
            entry.kind
        );
    }
}

#[test]
fn breaks_in_table_cells_keep_the_grid_and_only_move_that_column() {
    let before = "| Name | Other |\n| --- | --- |\n| one한글 | stable |";
    let at = before.find('한').unwrap();
    let after = before.replace('한', "<br>한");
    let mut app = editor(before);
    caret(&mut app, at);
    let old = app.state().selection();
    line_break(&mut app);
    assert_eq!(app.text(), after);
    history(&mut app, before, old);
    for check in [&app, &editor(&after)] {
        let state = check.state();
        assert_eq!(state.index().blocks().len(), 1);
        assert_eq!(state.index().blocks()[0].semantic_leaf(), BlockKind::Table);
        let cells = state.layout().cell_lines(2).unwrap().collect::<Vec<_>>();
        assert_eq!(
            cells.iter().map(|c| c.column).collect::<Vec<_>>(),
            [0, 0, 1]
        );
        assert!(cells[1].line.y > cells[0].line.y);
        assert_eq!(cells[0].line.y, cells[2].line.y);
        assert!(!check
            .paint_plan()
            .lines
            .iter()
            .flat_map(|l| &l.runs)
            .any(|r| r.text.contains("<br>")));
    }
    assert_eq!(app.state().caret().offset, at + 4);
    press(&mut app, Key::Backspace, Modifiers::NONE);
    assert_eq!(app.text(), before);
    assert_eq!(app.state().caret().offset, at);
}

#[test]
fn only_bare_breaks_in_formatted_body_text_are_projected() {
    assert_eq!(visible("a<Br>b"), "a\nb");
    assert_eq!(visible("**a<br>b**"), "a\nb");
    assert_eq!(visible("[a<br>b](path)"), "a\nb");
    assert_eq!(visible("`a<br>b`"), "a<br>b");
    assert_eq!(visible("a\\<br>b"), "a<br>b");
    assert_eq!(visible("a<br class='x'>b"), "a<br class='x'>b");
    assert_eq!(visible("a<bravo>b"), "a<bravo>b");
    assert_eq!(visible("a\\\\\nb"), "a\\\nb");
}

#[test]
fn find_spans_a_single_rendered_break_and_raw_find_matches_its_spelling() {
    for (marker, syntax) in [("<br>", "br"), ("\\\n", "\\"), ("  \n", "  ")] {
        let raw = format!("abc{marker}한글");
        let mut app = editor(&raw);
        let search = |app: &Editor, query: &str| {
            kern_view::SearchDocument::build(app.state().index(), None, || false)
                .unwrap()
                .search(query, || false)
                .unwrap()
                .matches()
                .to_vec()
        };
        assert_eq!(
            search(&app, "abc\n한글"),
            std::iter::once(0..raw.len()).collect::<Vec<_>>(),
            "{raw:?}"
        );
        assert!(search(&app, syntax).is_empty(), "{raw:?}");
        app.state_mut().set_source_mode(true);
        let p = raw.find(syntax).unwrap();
        assert_eq!(
            search(&app, syntax),
            std::iter::once(p..p + syntax.len()).collect::<Vec<_>>(),
            "{raw:?}"
        );
    }
}

#[test]
fn consecutive_breaks_have_distinct_caret_positions_including_at_the_end() {
    for raw in ["a<br><br>", "a<br><br>b", "a\\\n\\\n", "a\\\n\\\nb"] {
        let mut app = editor(raw);
        caret(&mut app, 1);
        let mut y = app.state().caret_rect().unwrap().y;
        for n in 1..=2 {
            press(&mut app, Key::Right, Modifiers::NONE);
            let pos = 1 + n * if raw.contains('<') { 4 } else { 2 };
            assert_eq!(app.state().caret().offset, pos, "{raw:?}");
            let rect = app.state().caret_rect().unwrap();
            assert!(rect.y > y, "{raw:?} after break {n} {y} -> {rect:?}");
            y = rect.y;
        }
        for _ in 0..2 {
            press(&mut app, Key::Backspace, Modifiers::NONE);
        }
        assert_eq!(
            app.text(),
            if raw.ends_with('b') { "ab" } else { "a" },
            "{raw:?}"
        );
    }
}

#[test]
fn consecutive_and_empty_cell_breaks_move_independently() {
    for (before, after) in [
        ("", ""),
        ("abc", ""),
        ("abc", "한글"),
        ("", "한글"),
        ("אב", "גד"),
    ] {
        for rule in ["---", ":---:", "---:"] {
            let raw = format!("| A | B |\n| {rule} | --- |\n| {before}<br><br>{after} | stable |");
            let mut app = editor(&raw);
            let pos = raw.find('<').unwrap();
            let cells = app
                .state()
                .layout()
                .cell_lines(2)
                .unwrap()
                .collect::<Vec<_>>();
            assert_eq!(cells.len(), 4, "{raw:?} {cells:#?}");
            caret(&mut app, pos);
            for (i, c) in cells[..3].iter().enumerate() {
                assert_eq!(app.state().caret().offset, pos + 4 * i, "{raw:?}");
                let y = app.state().caret_rect().unwrap().y;
                assert!(
                    y >= c.line.y && y < c.line.y + c.line.height,
                    "{raw:?} at {i} y={y} cell={:?}",
                    c.line
                );
                if i != 2 {
                    // Arrow keys in a right-to-left run move visually.
                    let next = if i == 0 && before == "אב" {
                        Key::Left
                    } else {
                        Key::Right
                    };
                    press(&mut app, next, Modifiers::NONE);
                }
            }
            let back = if after == "גד" {
                Key::Right
            } else {
                Key::Left
            };
            press(&mut app, back, Modifiers::NONE);
            assert_eq!(app.state().caret().offset, pos + 4, "{raw:?}");
            press(&mut app, Key::Delete, Modifiers::NONE);
            assert_eq!(app.text(), raw.replacen("<br>", "", 1), "{raw:?}");
        }
    }
}

#[test]
fn split_code_stays_formatted_inside_a_cell() {
    let before = "| A | B |\n| --- | --- |\n| `abc한글` | stable |";
    let mut app = editor(before);
    let at = before.find('한').unwrap();
    caret(&mut app, at);
    line_break(&mut app);
    assert_eq!(app.text(), before.replace('한', "`<br>`한"));
    assert_eq!(app.state().layout().cell_lines(2).unwrap().count(), 3);
}

#[test]
fn enter_after_an_item_continuation_uses_the_original_marker() {
    for (line, next) in [
        ("- one", "- "),
        ("10. one", "11. "),
        ("- [x] one", "- [ ] "),
        ("> - one", "> - "),
        ("1. parent\n   - one", "   - "),
        ("[x] one", "[ ] "),
    ] {
        let mut app = editor(line);
        caret(&mut app, line.len());
        line_break(&mut app);
        app.handle(Event::Text("two".into()));
        let continued = app.text();
        let prior = app.state().selection();
        press(&mut app, Key::Enter, Modifiers::NONE);
        assert_eq!(app.text(), format!("{continued}\n{next}"), "{line:?}");
        history(&mut app, &continued, prior);
    }
}

#[test]
fn backspace_and_delete_join_lines_across_soft_break_indentation() {
    for raw in [
        "- one",
        "10. one",
        "> one",
        "> - one",
        "- [x] one",
        "[x] one",
        "1. parent\n   - one",
    ] {
        let mut app = editor(raw);
        caret(&mut app, raw.len());
        line_break(&mut app);
        app.handle(Event::Text("two".into()));
        let text = app.text();
        for (key, start) in [
            (Key::Backspace, text.find("two").unwrap()),
            (Key::Delete, raw.len()),
        ] {
            let mut reopened = editor(&text);
            caret(&mut reopened, start);
            let before = reopened.state().selection();
            press(&mut reopened, key, Modifiers::NONE);
            assert_eq!(reopened.text(), format!("{raw}two"), "{key:?} {text:?}");
            history(&mut reopened, &text, before);
        }
    }
}

#[test]
fn a_break_does_not_swallow_padding_or_the_following_item() {
    for raw in [
        "- one",
        "10. one",
        "> one",
        "- [x] one",
        "> - one",
        "[x] one",
    ] {
        let mut app = editor(raw);
        caret(&mut app, raw.len());
        line_break(&mut app);
        let split = app.text();
        let prior = app.state().selection();
        press(&mut app, Key::Backspace, Modifiers::NONE);
        assert_eq!(app.text(), raw, "empty {split:?}");
        history(&mut app, &split, prior);
        let mut more = editor(&format!("{split}  tail"));
        caret(&mut more, raw.len());
        press(&mut more, Key::Delete, Modifiers::NONE);
        assert_eq!(more.text(), format!("{raw}  tail"), "{split:?}");
    }
}

#[test]
fn checked_tasks_links_and_inline_styles_keep_literal_breaks_out_of_the_painted_text() {
    for marker in ["\\\n", "  \n", "\t\n", "<br>"] {
        for before in [
            "[x] task",
            "- [x] task",
            "> [!NOTE] Title",
            "**word**",
            "[label](path)",
        ] {
            let raw = format!("{before}{marker}next");
            let app = editor(&raw);
            assert!(
                app.state()
                    .layout()
                    .block_display_map(0)
                    .unwrap()
                    .entries()
                    .iter()
                    .any(|e| matches!(e.kind, DisplayKind::MarkdownBreak { .. })
                        && e.source.start == before.len()
                        && e.source.end == before.len() + marker.len()),
                "{raw:?}"
            );
        }
    }
}

#[test]
fn a_break_in_the_middle_of_a_style_keeps_both_runs_and_one_undo() {
    for (open, close) in [
        ("**", "**"),
        ("*", "*"),
        ("~~", "~~"),
        ("\x60", "\x60"),
        ("[", "](doc.md)"),
    ] {
        for (a, b) in [("alpha", "beta"), ("한글", "中文")] {
            let raw = format!("{open}{a}{b}{close}");
            let mut app = editor(&raw);
            caret(&mut app, open.len() + a.len());
            let before = app.state().selection();
            line_break(&mut app);
            assert_eq!(
                app.text(),
                format!("{open}{a}{close}\\\n{open}{b}{close}"),
                "{raw:?}"
            );
            history(&mut app, &raw, before);
            assert_eq!(visible(&app.text()), format!("{a}\n{b}"), "{raw:?}");
        }
    }
}

#[test]
fn an_unclosed_backtick_keeps_trailing_markers_literal() {
    for spelling in ["  ", "\t", "\\"] {
        let raw = format!("\x60unterminated{spelling}\nnext");
        assert_eq!(visible(&raw), raw, "{spelling:?}");
        let balanced = format!("\x60closed\x60{spelling}\nnext");
        assert_eq!(visible(&balanced), "closed\nnext", "{spelling:?}");
    }
}

#[test]
fn standalone_html_breaks_including_list_placeholders_are_not_shown_as_raw_tags() {
    for raw in [
        "<br>",
        "one<br>two<BR/>three<br />four",
        "- <br />\n\n  1. [x] Nested checked",
        "1. <br/>",
        "> <br/>",
        "<br />\nnext",
        "before\n<br />\nafter",
    ] {
        let output = visible(raw);
        assert!(
            !output.to_ascii_lowercase().contains("<br"),
            "{raw:?} -> {output:?}"
        );
        assert!(output.contains('\n'), "{raw:?}");
    }
    for raw in [
        "<pre>\none<br>two\n</pre>",
        "~~~\n<br />\n~~~",
        "\x60a<br>b\x60",
    ] {
        assert!(visible(raw).contains("<br"), "{raw:?}");
    }
}

#[test]
fn formatting_the_text_on_both_sides_of_a_break_cannot_restyle_the_marker() {
    for marker in ["<br>", "\\\n", "  \n", "\t\n"] {
        for key in ['b', 'i', 'x', 'e'] {
            let raw = format!("abc{marker}한글");
            let mut app = editor(&raw);
            app.state_mut().apply(Command::SelectAll);
            let before = app.state().selection();
            let modifiers = if key == 'x' {
                Modifiers::CTRL_SHIFT
            } else {
                Modifiers::CTRL
            };
            press(&mut app, Key::Char(key), modifiers);
            assert_ne!(app.text(), raw, "{key} {raw:?}");
            assert!(
                app.text().contains(marker),
                "{key} {raw:?} -> {:?}",
                app.text()
            );
            assert_eq!(
                visible(&app.text()),
                "abc\n한글",
                "{key} {raw:?} -> {:?}",
                app.text()
            );
            history(&mut app, &raw, before);
            press(&mut app, Key::Char(key), modifiers);
            assert_eq!(app.text(), raw, "toggle {key} {raw:?}");
        }
    }
}
