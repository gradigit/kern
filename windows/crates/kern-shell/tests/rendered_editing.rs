//! Default native editing is stable as the caret moves. Check both the
//! displayed runs and the Markdown that a real save will contain.
use kern_shell::{App, Config, Effect, Event, TabbedMetrics};
use kern_view::{
    Caret, Command, Composition, InlineFormat, Key, KeyEvent, MockMetrics, Modifiers, Motion,
    Reveal,
};
use std::ops::Range;

type Editor = App<TabbedMetrics<MockMetrics>>;

fn editor(text: &str) -> Editor {
    App::from_text(
        TabbedMetrics::new(MockMetrics::monospace(), 4).with_document_layout(),
        text,
        530.,
        380.,
    )
}
fn select(app: &mut Editor, span: Range<usize>) {
    app.state_mut()
        .set_selection_ends(Caret::before(span.start), Caret::before(span.end));
}
fn plain(app: &Editor) -> String {
    app.paint_plan()
        .lines
        .iter()
        .flat_map(|l| l.runs.iter().map(|r| r.text.as_str()))
        .collect()
}
fn apply(app: &mut Editor, edit: Command) {
    app.state_mut().apply(edit);
    app.state().assert_invariants();
}

#[test]
fn a_collapsed_reference_hides_one_suffix_preserves_literal_brackets_and_deletes_cleanly() {
    let raw = "[ref]: /url\n\n[ref][][]";
    let mut app = editor(raw);
    assert_eq!(plain(&app), "ref[]");
    let at = raw.rfind("[ref]").unwrap() + 1;
    select(&mut app, at..at + 3);
    apply(&mut app, Command::Delete);
    assert_eq!(app.text(), "[ref]: /url\n\n[]");
    apply(&mut app, Command::Undo);
    assert_eq!(app.text(), raw);
}

#[test]
fn render_is_stable_and_the_three_modes_share_history() {
    let text = "# Heading\n\nAn **important** [link](dest)";
    let mut app = editor(text);
    assert_eq!(plain(&app), "HeadingAn important link");
    let at = text.find("important").unwrap();
    select(&mut app, at..at);
    for _ in 0..8 {
        let outcome = app.state_mut().apply(Command::Move(Motion::Right));
        assert!(!outcome.layout_rebuilt);
        assert_eq!(plain(&app), "HeadingAn important link");
    }
    apply(&mut app, Command::Insert("!".into()));
    let edited = app.text();
    let rev = app.state().index().revision();
    let toggle = |key| Event::Key(KeyEvent::new(Key::Char(key)).with(Modifiers::CTRL_SHIFT));
    let effects = app.handle(toggle('r'));
    assert!(effects
        .iter()
        .any(|e| matches!(e, Effect::SaveConfig(c) if c.reveal_syntax)));
    assert!(plain(&app).contains("**importan!t**"));
    app.handle(toggle('m'));
    assert!(app.state().index().is_source());
    assert!(plain(&app).starts_with("# Heading"));
    app.handle(toggle('m'));
    assert_eq!(app.state().reveal(), Reveal::caret(at + 9));
    app.handle(toggle('r'));
    assert_eq!(app.state().reveal(), Reveal::NONE);
    assert_eq!(app.state().index().revision(), rev);
    assert_eq!(app.text(), edited);
    apply(&mut app, Command::Undo);
    assert_eq!(app.text(), text);
    let hybrid = editor(text).with_config(Config {
        reveal_syntax: true,
        ..Config::default()
    });
    assert!(plain(&hybrid).starts_with("# Heading"));
}

#[test]
fn deletion_crosses_hidden_markers_and_cleans_empty_pairs() {
    for (before, backspace, delete) in [
        ("**abc**", "**ab**", "**bc**"),
        ("_abc_", "_ab_", "_bc_"),
        ("`abc`", "`ab`", "`bc`"),
        ("~~abc~~", "~~ab~~", "~~bc~~"),
        (
            "[abc](https://example.com)",
            "[ab](https://example.com)",
            "[bc](https://example.com)",
        ),
        ("**_x_**", "", ""),
        ("[**x**](url)", "", ""),
        ("$x^2$", "", ""),
        ("![alt](photo.jpg)", "", ""),
        ("\\*", "", ""),
    ] {
        for (at, command, after) in [
            (before.len(), Command::Backspace, backspace),
            (0, Command::Delete, delete),
        ] {
            let mut app = editor(before);
            select(&mut app, at..at);
            apply(&mut app, command.clone());
            assert_eq!(app.text(), after, "{command:?} on {before:?}");
            apply(&mut app, Command::Undo);
            assert_eq!(app.text(), before);
            apply(&mut app, Command::Redo);
            assert_eq!(app.text(), after);
        }
    }
}

#[test]
fn selections_keep_delimiters_on_the_surviving_text() {
    for (before, picked, replacement, after) in [
        ("**bold** today", "ld** to", "", "**bo**day"),
        ("before **bold**", "re **bo", "", "befo**ld**"),
        (
            "[label](file.md) tail",
            "el](file.md) ta",
            "!",
            "[lab](file.md)!il",
        ),
        ("[label](file.md)", "label", "새 이름", "[새 이름](file.md)"),
        ("**bold**", "bold", "", ""),
        ("**bold**", "**b", "", "**old**"),
        ("**bold**", "d**", "", "**bol**"),
        (
            "first *one* and **two** end",
            "ne* and **t",
            "",
            "first *o***wo** end",
        ),
        ("**one** then", "one** ", "", "then"),
        ("**one**", "one", "two", "**two**"),
    ] {
        let mut app = editor(before);
        let at = before.find(picked).unwrap();
        select(&mut app, at..at + picked.len());
        let cmd = if replacement.is_empty() {
            Command::DeleteSelection
        } else {
            Command::InsertPaste(replacement.into())
        };
        apply(&mut app, cmd);
        assert_eq!(app.text(), after, "{picked:?} in {before:?}");
        apply(&mut app, Command::Undo);
        assert_eq!(app.text(), before);
        assert_eq!(app.state().selected_source(), picked);
    }
}

#[test]
fn split_inline_constructs_preserves_both_paragraphs() {
    for (before, at, after) in [
        ("**abcd**", 4, "**ab**\n\n**cd**"),
        ("[abcd](url)", 3, "[ab](url)\n\n[cd](url)"),
        ("**_abcd_**", 5, "**_ab_**\n\n**_cd_**"),
    ] {
        let mut app = editor(before);
        select(&mut app, at..at);
        apply(&mut app, Command::Enter);
        assert_eq!(app.text(), after);
        apply(&mut app, Command::Insert("x".into()));
        assert_eq!(app.text(), after.replace("cd", "xcd"));
        apply(&mut app, Command::Undo);
        apply(&mut app, Command::Undo);
        assert_eq!(app.text(), before);
    }
}

#[test]
fn typed_pasted_and_composed_text_stays_behind_block_prefixes() {
    for prefix in ["# ", "> ", "- ", "- [ ] ", "2. [x] ", "## [x] ", "[] "] {
        let before = format!("{prefix}body");
        for edit in [
            Command::Insert("글".into()),
            Command::InsertPaste("글".into()),
            Command::CommitComposition(Some("글".into())),
        ] {
            let mut app = editor(&before);
            if matches!(edit, Command::CommitComposition(_)) {
                apply(
                    &mut app,
                    Command::SetComposition(Some(Composition {
                        range: 0..0,
                        text: "ㄱ".into(),
                    })),
                );
            }
            apply(&mut app, edit);
            assert_eq!(app.text(), format!("{prefix}글body"));
            apply(&mut app, Command::Undo);
            assert_eq!(app.text(), before);
        }
    }
    for (before, expected) in [
        ("# heading", "heading"),
        ("- [x] task", "- task"),
        ("> Quote", "Quote"),
    ] {
        let mut app = editor(before);
        apply(&mut app, Command::Backspace);
        assert_eq!(app.text(), expected);
    }
}

#[test]
fn formatting_preserves_the_source_selection_and_undo_after_source_edit() {
    let mut app = editor("한글🙂");
    apply(&mut app, Command::SelectAll);
    apply(&mut app, Command::ToggleFormat(InlineFormat::Bold));
    assert_eq!(app.text(), "**한글🙂**");
    assert_eq!(app.state().selected_source(), "한글🙂");
    assert_eq!(plain(&app), "한글🙂");
    apply(&mut app, Command::ToggleFormat(InlineFormat::Bold));
    assert_eq!(app.text(), "한글🙂");
    let mut app = editor("![xy](dest)");
    app.state_mut().set_source_mode(true);
    select(&mut app, 3..3);
    apply(&mut app, Command::Insert("z".into()));
    apply(&mut app, Command::Undo);
    app.state_mut().set_source_mode(false);
    apply(&mut app, Command::Redo);
    assert_eq!(app.text(), "![xzy](dest)");
    assert!(matches!(app.state().caret().offset, 0 | 12));
}

#[test]
fn extended_graphemes_are_single_units_for_keyboard_mouse_and_delete() {
    for unit in ["e\u{301}", "👨‍👩‍👧‍👦", "👩🏽‍💻", "🇰🇷", "한", "क्‍ष"]
    {
        for source in [false, true] {
            let text = format!("a{unit}b");
            let mut app = editor(&text);
            app.state_mut().set_source_mode(source);
            let stops = app.state().line_stops(0).unwrap();
            assert!(
                !stops
                    .stops()
                    .iter()
                    .any(|s| 1 < s.source && s.source < 1 + unit.len()),
                "{unit:?} {stops:?}"
            );
            select(&mut app, 1..1);
            apply(&mut app, Command::Move(Motion::Right));
            assert_eq!(app.state().caret().offset, 1 + unit.len(), "{unit}");
            apply(&mut app, Command::Backspace);
            assert_eq!(app.text(), "ab");
            apply(&mut app, Command::Undo);
            apply(&mut app, Command::Move(Motion::Left));
            assert_eq!(app.state().caret().offset, 1);
            apply(&mut app, Command::Delete);
            assert_eq!(app.text(), "ab");
        }
    }
}

#[test]
fn empty_selection_arms_typing_without_inserting_a_rule_or_fence() {
    for (format, marker) in [
        (InlineFormat::Bold, "**"),
        (InlineFormat::Italic, "*"),
        (InlineFormat::Code, "`"),
        (InlineFormat::Strike, "~~"),
    ] {
        let mut app = editor("");
        apply(&mut app, Command::ToggleFormat(format));
        assert_eq!(app.text(), "");
        assert!(app.state().typing_style(format));
        assert!(!app.state().can_undo());
        for ch in "hello".chars() {
            apply(&mut app, Command::Insert(ch.to_string()));
        }
        assert_eq!(app.text(), format!("{marker}hello{marker}"));
        assert_eq!(plain(&app), "hello");
        apply(&mut app, Command::Undo);
        assert_eq!(app.text(), "");
        apply(&mut app, Command::Redo);
        assert_eq!(app.text(), format!("{marker}hello{marker}"));
    }
    let mut app = editor("- [ ] ");
    select(&mut app, 6..6);
    apply(&mut app, Command::ToggleFormat(InlineFormat::Bold));
    for ch in "a word 한글".chars() {
        apply(&mut app, Command::Insert(ch.to_string()));
        assert!(!plain(&app).contains('*'));
    }
    apply(&mut app, Command::ToggleFormat(InlineFormat::Bold));
    apply(&mut app, Command::Insert(" normal".into()));
    assert_eq!(app.text(), "- [ ] **a word 한글** normal");
    assert!(!app.state().typing_style(InlineFormat::Bold));
}

#[test]
fn redo_restores_the_final_backward_selection_in_every_view() {
    for (reveal, raw) in [(false, false), (true, false), (false, true)] {
        let mut app = editor("a 한🙂 b");
        app.state_mut().set_reveal_syntax(reveal);
        app.state_mut().set_source_mode(raw);
        app.state_mut()
            .set_selection_ends(Caret::before(9), Caret::before(2));
        apply(&mut app, Command::ToggleFormat(InlineFormat::Bold));
        let selected = app.state().selection();
        assert_eq!(app.state().selected_source(), "한🙂");
        apply(&mut app, Command::Undo);
        apply(&mut app, Command::Redo);
        assert_eq!(app.state().selection(), selected);
    }
}

#[test]
fn typing_at_a_rendered_code_header_edits_the_body_and_keeps_the_fence() {
    for body in ["".to_owned(), "hello\n".into(), "let x = 1;\n".repeat(8000)] {
        let text = format!("```rust\n{body}```\n");
        let mut app = editor(&text);
        let body_start = "```rust\n".len();
        apply(&mut app, Command::Insert("한".into()));
        assert_eq!(app.state().caret().offset, body_start + "한".len());
        if body.len() > 32768 {
            assert_eq!(app.state().index().last_reparse_range().unwrap().len(), 1);
        }
        let tail = if body.is_empty() { "\n" } else { &body };
        assert_eq!(app.text(), format!("```rust\n한{tail}```\n"));
        apply(&mut app, Command::Undo);
        assert_eq!(app.text(), text);
        select(&mut app, body_start..body_start);
        apply(&mut app, Command::Backspace);
        assert_eq!(app.text(), text);
        app.state_mut().set_source_mode(true);
        select(&mut app, 0..0);
        apply(&mut app, Command::Insert("X".into()));
        assert_eq!(app.text(), format!("X{text}"));
    }
}

#[test]
fn editing_part_of_a_multi_page_style_keeps_its_distant_text_and_delimiters() {
    let body = "a".repeat(48000);
    let doc = format!("**{body}**");
    let mut app = editor(&doc);
    let page = app.state().index().block_byte_range(0).unwrap();
    select(&mut app, 2..page.end);
    apply(&mut app, Command::Backspace);
    assert_eq!(app.text().len(), doc.len() - page.end + 2);
    assert_eq!(app.text(), format!("**{}**", &body[page.end - 2..]));
    apply(&mut app, Command::Undo);
    select(&mut app, 6050..6050);
    apply(&mut app, Command::Enter);
    assert_eq!(app.text().len(), doc.len() + 6);
    assert_eq!(
        app.text(),
        format!("{}**\n\n**{}", &doc[..6050], &doc[6050..])
    );
    apply(&mut app, Command::Undo);
    assert_eq!(app.text(), doc);
}

#[test]
fn code_caret_and_structural_breaks_agree_across_layout_pages() {
    for (open, close) in [("```rust\n", "```"), ("  ~~~c\r\n", "   ~~~")] {
        for body in [
            "".to_string(),
            "abc\r\n".into(),
            "a\n".repeat(40960 - open.len() / 2),
        ] {
            let text = format!("{open}{body}{close}");
            let mut app = editor(&text);
            let expected = app
                .state()
                .layout()
                .caret_rect_with(open.len(), kern_core::Affinity::After)
                .unwrap();
            assert_eq!(app.state().caret_rect().unwrap().y, expected.y);
            apply(&mut app, Command::Backspace);
            assert_eq!(app.text(), text);
            if !body.is_empty() {
                let end = open.len() + body.trim_end_matches(['\n', '\r']).len();
                select(&mut app, end..end);
                apply(&mut app, Command::Delete);
                assert_eq!(app.text(), text);
            }
            select(&mut app, text.len()..text.len());
            apply(&mut app, Command::Insert("q".into()));
            if body.is_empty() {
                assert_eq!(app.text(), format!("{open}q\n{close}"));
            } else {
                let mut expected = text.clone();
                expected.insert(open.len() + body.trim_end_matches(['\n', '\r']).len(), 'q');
                assert_eq!(app.text(), expected);
            }
        }
    }
}
