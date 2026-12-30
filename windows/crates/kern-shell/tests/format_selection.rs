//! Formatting shortcuts operate on visible text across Markdown blocks.
//! Verify saved spelling, selection direction, and the real undo boundary.
use kern_shell::{App, Event, TabbedMetrics};
use kern_view::{Caret, Command, Key, KeyEvent, MockMetrics, Modifiers};
use std::ops::Range;

type Editor = App<TabbedMetrics<MockMetrics>>;

fn editor(text: &str) -> Editor {
    App::from_text(
        TabbedMetrics::new(MockMetrics::monospace(), 4).with_document_layout(),
        text,
        540.,
        700.,
    )
}

fn select(app: &mut Editor, span: Range<usize>, backwards: bool) {
    let (a, b) = (Caret::before(span.start), Caret::before(span.end));
    if backwards {
        app.state_mut().set_selection_ends(b, a)
    } else {
        app.state_mut().set_selection_ends(a, b)
    }
}

fn format(app: &mut Editor, key: char) {
    let mods = if key == 'x' {
        Modifiers::CTRL_SHIFT
    } else {
        Modifiers::CTRL
    };
    app.handle(Event::Key(KeyEvent::new(Key::Char(key)).with(mods)));
    app.state().assert_invariants();
}

fn check(text: &str, span: Range<usize>, key: char, expected: &str) {
    for (source, reveal) in [(false, false), (false, true), (true, false)] {
        for backwards in [false, true] {
            let mut app = editor(text);
            app.state_mut().set_reveal_syntax(reveal);
            app.state_mut().set_source_mode(source);
            select(&mut app, span.clone(), backwards);
            let initial = app.state().selection();
            format(&mut app, key);
            assert_eq!(
                app.text(),
                expected,
                "key={key}, {initial:?}, source={source}, reveal={reveal}"
            );
            let formatted = app.state().selection();
            assert_eq!(formatted.head.offset < formatted.anchor.offset, backwards);
            app.state_mut().apply(Command::Undo);
            assert_eq!(app.text(), text);
            assert_eq!(app.state().selection(), initial);
            assert!(!app.state().can_undo());
            app.state_mut().apply(Command::Redo);
            assert_eq!(app.text(), expected);
            assert_eq!(app.state().selection(), formatted);
            format(&mut app, key);
            assert_eq!(
                app.text(),
                text,
                "second toggle with {key}, source={source}, reveal={reveal}"
            );
        }
    }
}

#[test]
fn toggle_across_paragraphs_leaves_prefixes_closing_hashes_and_line_endings_in_place() {
    let raw = "# First ###\n\n> - [ ] 한🙂  \n>   next\n\n9) Last\n\nTitle\n=====\n";
    for (key, m) in [('b', "**"), ('i', "*"), ('x', "~~"), ('e', "`")] {
        let expected=format!("# {m}First{m} ###\n\n> - [ ] {m}한🙂{m}  \n>   {m}next{m}\n\n9) {m}Last{m}\n\n{m}Title{m}\n=====\n");
        check(raw, 0..raw.len(), key, &expected);
    }
}

#[test]
fn partial_endpoints_and_literal_code_blocks_are_direction_independent() {
    let raw = "a first\n\n```rust\nlet x = 1;\n```\n\n    indented\n\nlast z";
    let expected = "a **first**\n\n```rust\nlet x = 1;\n```\n\n    indented\n\n**last** z";
    check(raw, 2..raw.len() - 2, 'b', expected);
    let raw = "one\n\n```\ntext\n```";
    check(raw, 0..raw.len(), 'i', "*one*\n\n```\ntext\n```");
}

#[test]
fn table_cells_link_targets_references_and_widgets_keep_their_structure() {
    let raw =
        "| a | b |\n|---|:--:|\n| c | [link](u) |\n\n![logo](a.png)\n\n[ref][]\n\n[ref]: /url\n";
    let expected="| **a** | **b** |\n|---|:--:|\n| **c** | [**link**](u) |\n\n![logo](a.png)\n\n**[ref][]**\n\n[ref]: /url\n";
    check(raw, 0..raw.len(), 'b', expected);
}

#[test]
fn a_heading_stays_a_heading_even_for_a_single_line_selection() {
    check("## Title", 0..8, 'b', "## **Title**");
    check("- [ ] 할 일", 0.."- [ ] 할 일".len(), 'i', "- [ ] *할 일*");
}

#[test]
fn first_selected_character_sets_one_toggle_for_every_line() {
    for (raw, expected) in [
        (
            "**first**\n\nsecond\n\n**third**",
            "first\n\nsecond\n\nthird",
        ),
        (
            "first\n\n**second**\n\nthird",
            "**first**\n\n**second**\n\n**third**",
        ),
        ("**a\nb**\n\n**c**", "a\nb\n\nc"),
    ] {
        let mut app = editor(raw);
        app.state_mut().apply(Command::SelectAll);
        format(&mut app, 'b');
        assert_eq!(app.text(), expected);
        app.state_mut().apply(Command::Undo);
        assert_eq!(app.text(), raw);
    }
}

#[test]
fn impossible_punctuation_keeps_the_whole_document_selection_and_undo_stack() {
    for (text, keys) in [
        ("a?b", "bix"),
        ("a?\n\nalso selected", "bi"),
        ("start\n\na!b", "bix"),
    ] {
        for key in keys.chars() {
            let mut app = editor(text);
            let span = match text {
                "a?b" => 1..2,
                "a?\n\nalso selected" => 1..text.len(),
                _ => 0..text.len() - 1,
            };
            select(&mut app, span, true);
            let before = app.state().selection();
            let revision = app.state().index().revision();
            format(&mut app, key);
            assert_eq!(app.text(), text);
            assert_eq!(app.state().selection(), before);
            assert_eq!(app.state().index().revision(), revision);
            assert!(!app.state().can_undo());
            assert!(!app.is_dirty());
            let message = app.status_info().message.unwrap();
            assert!(message.contains("Text unchanged"));
            assert_eq!(
                app.paint_plan().status.unwrap().items,
                vec![("message".into(), message)]
            );
            for _ in 0..3 {
                app.handle(Event::FileTick);
                assert!(app.status_info().message.is_some());
            }
            let effects = app.handle(Event::FileTick);
            assert!(effects
                .iter()
                .any(|e| matches!(e, kern_shell::Effect::Repaint)));
            assert!(app.status_info().message.is_none());
        }
    }
}

#[test]
fn strike_can_accept_punctuation_at_a_line_end_where_emphasis_cannot() {
    let text = "a?\n\nalso selected";
    check(text, 1..text.len(), 'x', "a~~?~~\n\n~~also selected~~");
}

#[test]
fn nesting_uses_one_pair_around_selected_styles_and_their_punctuation() {
    for (text, key, expected) in [
        ("a *word*.", 'b', "**a *word*.**"),
        ("**strong**.", 'i', "***strong**.*"),
        ("a**bold**c", 'i', "*a**bold**c*"),
        ("foo**word**!", 'i', "*foo**word**!*"),
        ("**ab** a**b**", 'i', "_**ab** a**b**_"),
        ("*ab*. ~~a*b*~~", 'b', "__*ab*. ~~a*b*~~__"),
    ] {
        check(text, 0..text.len(), key, expected);
    }
    let mut app = editor("**aa*bb*cc**");
    select(&mut app, 8..10, false);
    format(&mut app, 'i');
    assert_eq!(app.text(), "**aa*bbcc***");
    assert_eq!(app.state().selected_source(), "cc");
}

#[test]
fn selecting_part_of_a_style_preserves_both_neighbours() {
    let mut app = editor("**one two three**");
    select(&mut app, 6..9, false);
    format(&mut app, 'b');
    assert_eq!(app.text(), "**one** two **three**");
    assert_eq!(app.state().selected_source(), "two");
    app.state_mut().apply(Command::Undo);
    assert_eq!(app.text(), "**one two three**");
}

#[test]
fn no_partial_edit_or_lost_redo_for_an_unrepresentable_tail() {
    for (text, end, key) in [
        ("first\n\n[ref][]\n\n[ref]: /url", 10, 'b'),
        ("first\n\n<https://example.org>", 12, 'i'),
        ("first\n\n[ref]\n\n[ref]: /url", 10, 'e'),
        ("first\n\na?b", 9, 'b'),
    ] {
        for backwards in [false, true] {
            let mut app = editor(text);
            app.state_mut().apply(Command::Insert("Z".to_owned()));
            app.state_mut().apply(Command::Undo);
            select(&mut app, 0..end, backwards);
            let before = app.state().selection();
            format(&mut app, key);
            assert_eq!(app.text(), text);
            assert_eq!(app.state().selection(), before);
            assert!(app
                .status_info()
                .message
                .unwrap()
                .contains("Text unchanged"));
            assert!(!app.state().can_undo());
            app.state_mut().apply(Command::Redo);
            assert_eq!(app.text(), format!("Z{text}"));
        }
    }
}

#[test]
fn code_in_tables_cannot_convert_a_literal_pipe_to_a_cell_boundary() {
    let text = "| a | `x|y` |\n|---|---|\n| b | `1|2` |";
    check(
        text,
        0..text.len(),
        'b',
        "| **a** | `x|y` |\n|---|---|\n| **b** | `1|2` |",
    );
    let mut app = editor(text);
    select(&mut app, 7..10, false);
    format(&mut app, 'e');
    assert_eq!(app.text(), text);
    assert!(app
        .status_info()
        .message
        .unwrap()
        .contains("Text unchanged"));
}

#[test]
fn task_and_callout_presentation_do_not_count_as_explicit_markdown_formatting() {
    for (raw, key, expected) in [
        ("- [x] Check ~~it~~", 'x', "- [x] ~~Check it~~"),
        ("> [!note] A **note**", 'b', "> [!note] **A note**"),
    ] {
        let mut app = editor(raw);
        app.state_mut().apply(Command::SelectAll);
        format(&mut app, key);
        assert_eq!(app.text(), expected);
    }
}

#[test]
fn a_paragraph_across_layout_pages_has_one_pair_of_delimiters() {
    let body = format!("{}end", "long 한글🙂 ".repeat(4800));
    let text = format!("before\n\n{body}\n\nafter");
    let mut app = editor(&text);
    assert!(app.state().index().blocks().len() > 3);
    select(&mut app, 8..8 + body.len(), true);
    let before = app.state().selection();
    format(&mut app, 'b');
    assert_eq!(app.text(), format!("before\n\n**{body}**\n\nafter"));
    assert_eq!(app.state().selected_source(), body);
    app.state_mut().apply(Command::Undo);
    assert_eq!(app.text(), text);
    assert_eq!(app.state().selection(), before);
}

#[test]
fn removing_a_style_cannot_turn_visible_punctuation_into_a_block_marker() {
    for (text, key, expected) in [
        ("**# Header**", 'b', "\\# Header"),
        ("**- item**", 'b', "\\- item"),
        ("**2**. List", 'b', "2\\. List"),
        ("**[a]**: url", 'b', "\\[a]: url"),
        ("**[ ] task**", 'b', "\\[ ] task"),
        ("- **> a**", 'b', "- \\> a"),
        ("# **title ###**", 'b', "# title \\###"),
        ("`# title`", 'e', "\\# title"),
        ("**~~~**", 'b', "\\~~~"),
    ] {
        let mut app = editor(text);
        app.state_mut().apply(Command::SelectAll);
        let visible = app.state().selected_display_text();
        format(&mut app, key);
        assert_eq!(app.text(), expected);
        app.state_mut().apply(Command::SelectAll);
        assert_eq!(app.state().selected_display_text(), visible);
        app.state_mut().apply(Command::Undo);
        assert_eq!(app.text(), text);
    }
}

#[test]
fn adjacent_markup_keeps_every_rendered_character_or_declines_the_whole_edit() {
    for a in ["plain", "**ab**", "_ab_", "*ab*", "한글🙂", "*a **b** c*"] {
        for b in [
            "word",
            "*a.*",
            "__b__",
            "[link](url)",
            "`xy`",
            "<https://x>",
        ] {
            for sep in ["", ". ", "\n\n"] {
                let text = format!("{a}{sep}{b}");
                for key in ['b', 'i', 'x', 'e'] {
                    let mut app = editor(&text);
                    app.state_mut().apply(Command::SelectAll);
                    let visible = app.state().selected_display_text();
                    format(&mut app, key);
                    if app.text() == text {
                        assert!(!app.state().can_undo());
                        assert!(app
                            .status_info()
                            .message
                            .unwrap()
                            .contains("Text unchanged"));
                    } else {
                        app.state_mut().apply(Command::SelectAll);
                        assert_eq!(
                            app.state().selected_display_text(),
                            visible,
                            "{text:?}, {key}"
                        );
                        app.state_mut().apply(Command::Undo);
                        assert_eq!(app.text(), text);
                    }
                }
            }
        }
    }
}

#[test]
fn turning_off_a_style_at_the_caret_keeps_the_same_visible_position() {
    for (text, start, expected, end) in [
        ("**- item**", 6, "\\- item", 5),
        ("**#**", 3, "\\#", 2),
        ("**한🙂**", 5, "한🙂", 3),
    ] {
        let mut app = editor(text);
        app.state_mut().set_caret(Caret::before(start));
        format(&mut app, 'b');
        assert_eq!(app.text(), expected);
        assert_eq!(app.state().selection().range(), end..end);
        app.state_mut().apply(Command::Undo);
        assert_eq!(app.text(), text);
        assert_eq!(app.state().selection().range(), start..start);
    }
}

#[test]
fn equivalent_adjacent_delimiters_preserve_the_other_style() {
    for (source, key, expected) in [
        ("a`b`c", 'e', "`abc`"),
        ("a `b` c", 'e', "`a b c`"),
        ("**ab**_ab_", 'b', "ab*ab*"),
        ("*ab****ab***", 'b', "__*abab*__"),
        ("***ab****ab*", 'b', "*abab*"),
        ("<https://x>", 'b', "**<https://x>**"),
    ] {
        let mut app = editor(source);
        app.state_mut().apply(Command::SelectAll);
        let visible = app.state().selected_display_text();
        format(&mut app, key);
        assert_eq!(app.text(), expected);
        app.state_mut().apply(Command::SelectAll);
        assert_eq!(app.state().selected_display_text(), visible);
        app.state_mut().apply(Command::Undo);
        assert_eq!(app.text(), source);
    }
}
