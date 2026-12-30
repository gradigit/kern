//! The native reading surface. Keep rendered glyphs, caret positions and
//! saved Markdown in agreement through navigation, reflow, edits and undo.
use kern_shell::{App, BlockPaint, Event, Role, Style, TabbedMetrics};
use kern_view::{Caret, Command, Key, KeyEvent, MockMetrics, Modifiers};

type Editor = App<TabbedMetrics<MockMetrics>>;

fn editor(text: &str) -> Editor {
    App::from_text(
        TabbedMetrics::new(MockMetrics::monospace(), 4).with_document_layout(),
        text,
        720.,
        800.,
    )
}
fn place(app: &mut Editor, at: usize) {
    app.state_mut()
        .set_selection_ends(Caret::before(at), Caret::before(at));
}
fn key(app: &mut Editor, key: Key, shift: bool) {
    let mut event = KeyEvent::new(key);
    if shift {
        event = event.with(Modifiers::SHIFT);
    }
    app.handle(Event::Key(event));
    app.state().assert_invariants();
}
fn visible(app: &Editor) -> String {
    app.paint_plan()
        .lines
        .iter()
        .flat_map(|l| l.runs.iter().map(|r| r.text.as_str()))
        .collect()
}

#[test]
fn fenced_tokens_color_visible_bytes_without_changing_metrics_or_source() {
    let code = "let answer = 42; // 한글";
    for (tag, rich) in [
        ("rust", true),
        ("rs", true),
        ("Rust linenos", true),
        ("unknown", true),
        ("", false),
    ] {
        let source = format!("before\n\n```{tag}\n{code}\n```\n");
        let app = editor(&source);
        let plan = app.paint_plan();
        let line = plan
            .lines
            .iter()
            .find(|l| l.runs.iter().any(|r| r.text.contains("answer")))
            .unwrap();
        assert_eq!(
            line.runs
                .iter()
                .map(|r| r.text.as_str())
                .collect::<String>(),
            code
        );
        for (token, role) in [
            ("let", Role::Link),
            ("42", Role::Math),
            ("// 한글", Role::Marker),
        ] {
            assert_eq!(
                line.runs
                    .iter()
                    .any(|r| r.text == token && r.style == Style::Syntax(role)),
                rich && (tag != "unknown" || token != "let"),
                "{tag}: {token:?} {line:?}"
            );
        }
        let mut at = source.find(code).unwrap();
        for run in &line.runs {
            assert!(run.shape.monospace);
            assert_eq!(run.x, app.state().layout().caret_rect(at).unwrap().x);
            at += run.text.len();
        }
        assert_eq!(source, app.text());
    }
}

#[test]
fn table_grid_shares_rules_and_retains_literal_pipes() {
    let source="| Key | Amount | Other |\n| --- | ---: | :---: |\n| 한글 | 2000 | long |\n| `a|b` | 2 | b |\n";
    let mut app = editor(source);
    let plan = app.paint_plan();
    let rows: Vec<_> = plan
        .lines
        .iter()
        .flat_map(|l| &l.markers)
        .filter_map(|m| match m {
            BlockPaint::TableRow {
                rect,
                dividers,
                header,
                divider,
            } => Some((rect, dividers, *header, *divider)),
            _ => None,
        })
        .collect();
    assert_eq!(rows.len(), 4, "{plan:#?}");
    for (i, (rect, dividers, header, divider)) in rows.iter().enumerate() {
        assert_eq!(rect.width, rows[0].0.width);
        assert!(std::rc::Rc::ptr_eq(rows[0].1, dividers));
        assert_eq!(dividers.len(), 2);
        assert!(0.0 < dividers[0] && dividers[0] < dividers[1] && dividers[1] < rect.width);
        assert_eq!(*header, i == 0);
        assert_eq!(*divider, i == 1);
    }
    let run = |s: &str| {
        plan.lines
            .iter()
            .flat_map(|l| &l.runs)
            .find(|r| r.text.trim() == s)
            .unwrap()
    };
    assert!(run("Key").shape.bold);
    assert!(!run("2000").shape.bold);
    assert_eq!(
        run("2000").x + run("2000").width,
        run("2").x + run("2").width
    );
    assert_eq!(
        run("long").x + run("long").width / 2.,
        run("b").x + run("b").width / 2.
    );
    assert_eq!(visible(&app).matches('|').count(), 1);
    assert!(visible(&app).contains("a|b"));
    app.handle(Event::Resize {
        width: 80.,
        height: 800.,
    });
    assert!(app.state().layout().table_wraps(0));
    assert_eq!(visible(&app).matches('|').count(), 1);
    assert!(visible(&app).contains("a|b"));
    assert_eq!(app.text(), source);
}

#[test]
fn tab_cycle_skips_delimiter_and_extends_last_row_as_one_edit() {
    for (header, divider, first, last, new) in [
        (
            "| A | B |",
            "|---|---|",
            "| 한글 | `a|b` |",
            "| y | z |",
            "|  |  |",
        ),
        ("A | B", "---|---", "한글 | `a|b`", "y | z", "  |  "),
    ] {
        for end in ["", "\n", "\n\nAfter"] {
            let source = format!("🌳\n\n{header}\n{divider}\n{first}\n{last}{end}");
            let mut app = editor(&source);
            place(&mut app, source.find('A').unwrap());
            key(&mut app, Key::Tab, true);
            assert_eq!(app.state().selected_source(), "A");
            for want in ["B", "한글", "`a|b`", "y", "z"] {
                key(&mut app, Key::Tab, false);
                assert_eq!(app.state().selected_source(), want, "{source:?}");
                assert_eq!(app.text(), source);
            }
            key(&mut app, Key::Tab, false);
            let expected = format!("🌳\n\n{header}\n{divider}\n{first}\n{last}\n{new}{end}");
            assert_eq!(app.text(), expected);
            assert!(
                app.state().layout().table_width(1).is_some(),
                "{expected:?}"
            );
            app.handle(Event::Text("data".into()));
            assert_eq!(app.text(), expected.replacen("  |", " data |", 1));
            app.state_mut().apply(Command::Undo);
            app.state_mut().apply(Command::Undo);
            assert_eq!(app.text(), source);
            app.state_mut().apply(Command::Redo);
            assert_eq!(app.text(), expected);
            key(&mut app, Key::Tab, true);
            assert_eq!(app.state().selected_source(), "z");
        }
    }
}

#[test]
fn enter_below_header_preserves_alignment_row_and_protects_separators() {
    let source = "| Note | Name |\n|:--|--:|\n| a | 한글 |";
    let mut app = editor(source);
    place(&mut app, source.find("Note").unwrap());
    key(&mut app, Key::Enter, false);
    assert_eq!(
        app.text(),
        "| Note | Name |\n|:--|--:|\n|  |  |\n| a | 한글 |"
    );
    app.state_mut().apply(Command::Undo);
    let pipe = source.find("| Name").unwrap();
    place(&mut app, pipe);
    key(&mut app, Key::Delete, false);
    assert_eq!(app.state().caret().offset, pipe + 1);
    key(&mut app, Key::Backspace, false);
    assert_eq!(app.state().caret().offset, pipe);
    assert_eq!(app.text(), source);
    app.state_mut().set_reveal_syntax(true);
    key(&mut app, Key::Delete, false);
    assert_eq!(app.text(), source.replacen("| Name", " Name", 1));
}

#[test]
fn deleting_a_word_in_a_rendered_cell_does_not_consume_a_grid_rule() {
    let source = "| Name | Value |\n|---|---|\n| hello | world |";
    let mut app = editor(source);
    let hello = source.find("hello").unwrap();
    place(&mut app, hello);
    app.state_mut().apply(Command::DeleteWordForward);
    assert_eq!(app.text(), source.replace("hello ", ""));
    app.state_mut().apply(Command::Undo);
    let boundary = source.find("| world").unwrap();
    for (at, cmd, after) in [
        (boundary, Command::DeleteWordForward, boundary + 1),
        (boundary + 1, Command::DeleteWordBackward, boundary),
    ] {
        place(&mut app, at);
        app.state_mut().apply(cmd);
        assert_eq!(app.state().caret().offset, after);
        assert_eq!(app.text(), source);
    }
}

#[test]
fn callout_aliases_keep_their_source_tags_and_native_title() {
    use kern_core::CalloutKind::*;
    for (labels, kind) in [
        ("NOTE info", Note),
        ("TIP hint", Tip),
        ("success Done CHECK", Success),
        ("warning WARN attention", Warning),
        ("CAUTION error Danger", Caution),
        ("important", Important),
    ] {
        for label in labels.split_whitespace() {
            let source = format!("> [!{label}]- Native by design\n> Keep **all** the words here.");
            let mut app = editor(&source);
            let tag = source.find("Native").unwrap();
            assert!(
                !visible(&app).contains("[!"),
                "{source}: {:?}",
                visible(&app)
            );
            let plan = app.paint_plan();
            let card = |p: &kern_shell::LinePaint| {
                p.markers.iter().find_map(|m| match m {
                    BlockPaint::Card {
                        first,
                        last,
                        callout: Some(k),
                        ..
                    } => Some((*first, *last, *k)),
                    _ => None,
                })
            };
            let first = &plan.lines[0];
            assert_eq!(card(first), Some((true, false, kind)));
            assert!(first.runs.first().unwrap().shape.bold);
            assert_eq!(card(&plan.lines[1]), Some((false, true, kind)));
            assert!(!plan.lines[1].runs.first().unwrap().shape.bold);
            place(&mut app, 0);
            app.handle(Event::Text("A ".into()));
            assert_eq!(
                app.text(),
                format!("{}A {}", &source[..tag], &source[tag..])
            );
            app.state_mut().apply(Command::Undo);
            assert_eq!(app.text(), source);
            place(&mut app, tag);
            key(&mut app, Key::Backspace, false);
            assert_eq!(
                app.text(),
                "> Native by design\n> Keep **all** the words here."
            );
            app.state_mut().apply(Command::Undo);
            assert_eq!(app.text(), source);
            app.handle(Event::Resize {
                width: 155.,
                height: 800.,
            });
            let plan = app.paint_plan();
            let cards = plan.lines.iter().filter_map(card).collect::<Vec<_>>();
            assert!(cards.len() > 2);
            assert_eq!(cards.len(), plan.lines.len());
            for (i, row) in cards.iter().enumerate() {
                assert_eq!(*row, (i == 0, i + 1 == cards.len(), kind));
            }
            let state = app.state();
            let fresh = kern_layout::Layout::build_with_inset(
                state.index(),
                state.width(),
                *state.metrics(),
                state.reveal(),
                state.inset(),
            );
            assert_eq!(state.layout().lines().collect::<Vec<_>>(), fresh.lines());
            app.state_mut().set_reveal_syntax(true);
            assert!(visible(&app).contains("[!"));
            app.state_mut().set_reveal_syntax(false);
            assert!(!visible(&app).contains("[!"));
        }
    }
}

#[test]
fn empty_callout_title_accepts_text_and_the_alias_does_not_consume_links_or_fences() {
    for source in ["> [!NOTE]\n> details", "> [!TIP]+\n> details", "> [!error]"] {
        let mut app = editor(source);
        assert!(!visible(&app).contains("[!"));
        place(&mut app, 0);
        app.handle(Event::Text("Title".into()));
        let at = source.find('\n').unwrap_or(source.len());
        assert_eq!(
            app.text(),
            format!("{}Title{}", &source[..at], &source[at..])
        );
        assert!(visible(&app).starts_with("Title"));
    }
    for source in [
        "> [!unknown] Plain",
        "[!NOTE] Plain",
        "> [!NOTE](link)",
        "> `[!NOTE]`",
        "> words [!TIP]",
        "```\n> [!NOTE]\n```",
        "> [!NOTE] Text\n\n[!NOTE]: https://example.com",
    ] {
        let app = editor(source);
        assert!(
            app.paint_plan()
                .lines
                .iter()
                .flat_map(|line| &line.markers)
                .all(|m| !matches!(
                    m,
                    BlockPaint::Card {
                        callout: Some(_),
                        ..
                    }
                )),
            "{source:?}"
        );
    }
}

#[test]
fn large_grid_reuses_columns_and_navigates_both_ways_across_layout_pages() {
    let mut text = String::from("intro\n\n| Name | Value |\n| :--- | ---: |\n");
    for row in 0..4000 {
        text.push_str(&format!("| 제{row:04} | {row} |\n"));
    }
    let mut app = editor(&text);
    let index = app.state().index();
    let group = index.logical_blocks(1);
    assert!(group.len() > 16);
    let start = index.block_byte_range(group.start).unwrap().end;
    let first = text[..start].trim_end_matches('\n').rfind(' ').unwrap() - 1;
    let a = text[..first].rfind(' ').unwrap() + 1;
    let next = start + 2;
    let word = &text[next..text[next..].find(' ').unwrap() + next];
    place(&mut app, a);
    let columns = app.state().layout().table_dividers(group.start).unwrap();
    key(&mut app, Key::Tab, false);
    assert_eq!(app.state().selected_source(), word);
    assert_eq!(app.state().selection().range().start, next);
    let later = app
        .state()
        .layout()
        .table_dividers(group.start + 1)
        .unwrap();
    assert_eq!(columns, later);
    key(&mut app, Key::Tab, true);
    assert_eq!(app.state().selection().range().start, a);
    let last = text.rfind("3999").unwrap();
    place(&mut app, last);
    let plan = app.paint_plan();
    assert!(
        !plan.lines.iter().any(|l| l.markers.iter().any(|m| matches!(
            m,
            BlockPaint::TableRow { header: true, .. } | BlockPaint::TableRow { divider: true, .. }
        )))
    );
    assert!(!visible(&app).contains('|'));
    app.handle(Event::Text("x".into()));
    assert_eq!(app.state().index().last_reparse_range().unwrap().len(), 1);
    app.state_mut().apply(Command::Undo);
    assert_eq!(app.text(), text);
    key(&mut app, Key::Tab, false);
    assert_eq!(app.text(), format!("{text}|  |  |\n"));
    app.state_mut().apply(Command::Undo);
    assert_eq!(app.text(), text);
    assert!(app.state().resident_blocks() < 12);
}

// Keep the samples in sync with KernTests/NativeMarkdownCodecSyntaxHighlightingMatrixTests.swift.
#[test]
fn fenced_language_matrix_matches_the_mac_examples() {
    for (tag, example) in [
        ("javascript", "// comment\nconst x = \"hi\"\nconsole.log(2)"),
        (
            "typescript",
            "interface User { id: string }\nconst x: number = 2",
        ),
        ("python", "# comment\ndef f(x: int):\n    return x + 1"),
        ("rust", "// comment\nlet x: i32 = 2;\nprintln!(\"{x}\");"),
        ("go", "// comment\nvar x int = 2\nfmt.Println(x)"),
        ("c", "/* comment */\nint x = 2;\nprintf(\"%d\", x);"),
        ("cpp", "// comment\nstd::string s = \"hi\";\nint x = 2;"),
        ("java", "// comment\nclass A { int x = 2; }"),
        ("kotlin", "// comment\nval x: Int = 2"),
        ("swift", "// comment\nlet x: Int = 2"),
        ("ruby", "# comment\nx = \"hi\"\nputs x"),
        ("php", "<?php\n// comment\n$z = 2;\necho \"hi\";"),
        ("sql", "-- comment\nSELECT 1 AS n;"),
        ("html", "<!-- comment -->\n<div id=\"a\">hi</div>"),
        ("css", "/* comment */\nbody { color: red; }"),
        ("scss", "// comment\n$x: 2;\nbody { color: $x; }"),
        ("yaml", "# comment\nname: kern\nenabled: true"),
        ("json", "{ \"name\": \"kern\", \"count\": 2 }"),
        ("toml", "# comment\n[app]\nname = \"kern\""),
        ("xml", "<?xml version=\"1.0\"?>\n<root id=\"a\">v</root>"),
        ("bash", "# comment\nx=\"hi\"\necho \"$x\""),
        ("powershell", "# comment\n$x = \"hi\"\nWrite-Host $x"),
        ("lua", "-- comment\nlocal x = 2"),
        ("haskell", "-- comment\nmodule M where\nx = 2"),
        ("elixir", "# comment\ndefmodule M do\n  def f, do: 2\nend"),
        ("clojure", "; comment\n(def x 2)"),
        ("scala", "// comment\nval x: Int = 2"),
        ("r", "# comment\nx <- 2\nprint(x)"),
        ("perl", "# comment\nmy $x = 2;\nprint $x;"),
        ("dart", "// comment\nfinal int x = 2;"),
        ("zig", "// comment\nconst x: i32 = 2;"),
        ("ocaml", "(* comment *)\nlet x = 2"),
        ("graphql", "# comment\ntype User { id: ID! }"),
        ("protobuf", "// comment\nsyntax = \"proto3\";\nmessage A {}"),
        ("dockerfile", "# comment\nFROM alpine\nRUN echo \"hi\""),
        ("makefile", "# comment\nCC := clang\nall:\n\t@echo \"ok\""),
        ("terraform", "# comment\nresource \"x\" \"y\" { count = 1 }"),
    ] {
        let source = format!("~~~{tag}\n{example}\n~~~\n");
        let app = editor(&source);
        let plan = app.paint_plan();
        let mut roles = Vec::new();
        for r in plan.lines.iter().flat_map(|l| &l.runs) {
            if let Style::Syntax(role) = r.style {
                if !roles.contains(&role) {
                    roles.push(role);
                }
            }
            assert!(r.shape.monospace, "{tag}: {r:?}");
        }
        assert!(roles.len() >= 2, "{tag}: {roles:?}");
        assert_eq!(visible(&app), example.replace('\n', ""), "{tag}");
        assert_eq!(source, app.text());
    }
}

fn painted_token(app: &Editor, text: &str, role: Role) -> bool {
    app.paint_plan()
        .lines
        .iter()
        .flat_map(|l| &l.runs)
        .any(|r| r.style == Style::Syntax(role) && r.text.contains(text))
}

#[test]
fn fenced_syntax_follows_nested_and_edited_languages_even_on_later_pages() {
    for (prefix, continuation) in [("", ""), ("> ", "> "), ("12. ", "    "), ("> - ", ">   ")] {
        let lines = format!("{continuation}let answer = 42; // 한글\n").repeat(1420);
        let source = format!("{prefix}~~~Rust args\n{lines}{continuation}~~~\n");
        let mut app = editor(&source);
        let last = source.rfind("answer").unwrap();
        for (at, rust) in [(0, true), (last, true), (last, false), (last, true)] {
            if !rust {
                app.state_mut().set_source_mode(true);
                let tag = source.find("Rust").unwrap();
                app.state_mut()
                    .set_selection_ends(Caret::before(tag), Caret::before(tag + 4));
                app.state_mut().apply(Command::Insert("bash".to_owned()));
                assert!(app.text().starts_with(&format!("{prefix}~~~bash ")));
                app.state_mut().set_source_mode(false);
            }
            place(&mut app, at);
            app.state_mut().scroll_range_into_view(at..at, false);
            assert_eq!(
                painted_token(&app, "// 한글", Role::Marker),
                rust,
                "{prefix:?} at {at}"
            );
            assert!(painted_token(&app, "42", Role::Math));
            if !rust {
                app.state_mut().apply(Command::Undo);
            }
        }
        assert_eq!(source, app.text());
    }
}

#[test]
fn fenced_syntax_survives_wide_unicode_pages_and_multiline_comments() {
    let unicode = format!(
        "~~~rust\n// {}\nlet answer = 42;\n~~~\n",
        "한글".repeat(11800)
    );
    let mut app = editor(&unicode);
    let offset = unicode.find("let").unwrap();
    place(&mut app, offset);
    app.state_mut()
        .scroll_range_into_view(offset..offset + 3, true);
    assert!(painted_token(&app, "let", Role::Link));
    let source = format!(
        "~~~rust\n/* read me\n{}inside_abc\n*/ let answer = 42;\n~~~\n",
        "let hidden = 123;\n".repeat(5000)
    );
    let mut app = editor(&source);
    let inside = source.find("inside_abc").unwrap();
    place(&mut app, inside);
    app.state_mut()
        .scroll_range_into_view(inside..inside + 8, true);
    assert!(painted_token(&app, "inside_abc", Role::Marker));
    assert!(painted_token(&app, "let", Role::Link));
    assert_eq!(app.text(), source);
}

fn callout_rows(app: &Editor) -> Vec<(String, kern_core::CalloutKind, bool, bool)> {
    app.paint_plan()
        .lines
        .iter()
        .filter_map(|line| {
            line.markers.iter().find_map(|marker| {
                let BlockPaint::Card {
                    first,
                    last,
                    callout: Some(kind),
                    ..
                } = marker
                else {
                    return None;
                };
                Some((
                    line.runs.iter().map(|run| run.text.as_str()).collect(),
                    *kind,
                    *first,
                    *last,
                ))
            })
        })
        .collect()
}

#[test]
fn quoted_gaps_continue_a_callout_but_unquoted_gaps_and_new_titles_end_it() {
    use kern_core::CalloutKind::{Caution, Note};
    for eol in ["\n", "\r\n"] {
        let source = "> [!NOTE] Start\n> first\n>\n> middle\n> \n>\n> last\n>\n> [!danger]+ Stop\n>\n> end\n\n> ordinary".replace('\n',eol);
        let mut app = editor(&source);
        let expected = vec![
            ("Start".into(), Note, true, false),
            ("first".into(), Note, false, false),
            ("middle".into(), Note, false, false),
            ("last".into(), Note, false, true),
            ("Stop".into(), Caution, true, false),
            ("end".into(), Caution, false, true),
        ];
        assert_eq!(callout_rows(&app), expected, "{source:?}");
        assert!(!visible(&app).contains("[!"));
        assert!(visible(&app).contains("ordinary"));
        place(&mut app, source.find("Start").unwrap());
        app.state_mut().set_reveal_syntax(true);
        assert!(visible(&app).contains("[!NOTE]"));
        assert_eq!(callout_rows(&app), expected[4..]);
        place(&mut app, source.find("ordinary").unwrap());
        assert_eq!(callout_rows(&app), expected);
        assert_eq!(app.text(), source);
    }
}

#[test]
fn nested_callouts_keep_depth_and_do_not_claim_separate_quotes_or_links() {
    use kern_core::CalloutKind::Tip;
    for prefix in ["> >", ">>", "  >   > ", "> > > > >"] {
        let source=format!("> outside\n{prefix} [!hint]- Tip title\n{prefix}\n{prefix} **strong**\n>\n> outer\n\n{prefix} [!TIP](url)\n{prefix}\n{prefix} ordinary");
        let app = editor(&source);
        let indent = if prefix == "  >   > " { "     " } else { "" };
        assert_eq!(
            callout_rows(&app),
            vec![
                (format!("{indent}Tip title"), Tip, true, false),
                (format!("{indent}strong"), Tip, false, true)
            ],
            "{source}"
        );
        assert!(!visible(&app).contains("[!hint]"));
        assert!(visible(&app).contains("!TIP"));
        assert_eq!(app.text(), source);
    }
}

#[test]
fn a_callout_tracks_edits_to_the_gap_and_title_without_stale_colors() {
    use kern_core::CalloutKind::{Note, Tip};
    let source = "> [!NOTE] Title\n>\n> second";
    let mut app = editor(source);
    let before = callout_rows(&app);
    assert_eq!(before.len(), 2);
    app.state_mut().set_reveal_syntax(true);
    place(&mut app, 4);
    app.state_mut()
        .set_selection_ends(Caret::before(4), Caret::before(8));
    app.state_mut().apply(Command::Insert("TIP".to_owned()));
    app.state_mut().set_reveal_syntax(false);
    assert_eq!(callout_rows(&app)[1].1, Tip);
    app.state_mut().apply(Command::Undo);
    assert_eq!(callout_rows(&app)[0].1, Note);
    assert_eq!(callout_rows(&app), before);
    app.state_mut().set_source_mode(true);
    assert!(callout_rows(&app).is_empty());
    let split = source.find("\n>\n").unwrap() + 1;
    app.state_mut()
        .set_selection_ends(Caret::before(split), Caret::before(split + 1));
    app.state_mut().apply(Command::DeleteSelection);
    assert_eq!(app.text(), "> [!NOTE] Title\n\n> second");
    app.state_mut().set_source_mode(false);
    assert_eq!(callout_rows(&app), vec![("Title".into(), Note, true, true)]);
    app.state_mut().apply(Command::Undo);
    assert_eq!(callout_rows(&app), before);
}

#[test]
fn callout_titles_outside_the_layout_window_still_distinguish_resolved_links() {
    use kern_core::CalloutKind::Warning;
    let body = "> first\n>\n> **next**\n>\n".repeat(900);
    for (title, tail, card) in [
        ("[!WARN] Title", "", true),
        ("[!WARN] Title", "\n\n[!WARN]: https://example.com", false),
        ("[!WARN](link)", "", false),
        ("[!some] Title", "", false),
    ] {
        let text = format!("> {title}\n>\n{body}> final{tail}");
        let mut app = editor(&text);
        // Jump repeatedly before the first paint to evict the initial
        // title and make the visible range start inside the same quote.
        for block in (90..1800).step_by(90) {
            let off = app.state().index().block_byte_range(block).unwrap().end - 1;
            place(&mut app, off);
        }
        place(&mut app, text.find("final").unwrap());
        assert!(app.state().layout().block_display_map(0).is_none());
        let rows = callout_rows(&app);
        if card {
            assert_eq!(
                rows.last(),
                Some(&("final".to_string(), Warning, false, true))
            );
            assert!(rows.iter().all(|(_, k, first, _)| *k == Warning && !first));
            assert!(rows.len() > 1);
        } else {
            assert!(rows.is_empty(), "{title}");
        }
        assert_eq!(app.text(), text);
    }
}

#[test]
fn callout_across_display_pages_is_one_card_even_on_direct_jump() {
    use kern_core::CalloutKind::Success;
    let text = format!(
        "> [!done] Title\n{}> final\n\nOutside",
        "> cell 한글 **text**\n".repeat(6000)
    );
    let mut app = editor(&text);
    let top = callout_rows(&app);
    assert_eq!(top[0], ("Title".into(), Success, true, false));
    assert!(top.iter().all(|(_, _, _, last)| !*last));
    place(&mut app, text.find("final").unwrap());
    let end = callout_rows(&app);
    assert_eq!(
        end.last(),
        Some(&("final".to_owned(), Success, false, true))
    );
    assert!(end
        .iter()
        .all(|(_, kind, first, _)| *kind == Success && !first));
    assert_eq!(app.text(), text);
}

#[test]
fn callouts_share_the_quote_depth_used_for_markdown_continuations() {
    use kern_core::CalloutKind::Note;
    // As with other quotes, a missing '>' in the middle of the same
    // paragraph is a lazy continuation. A shallower next block ends it.
    for prefix in ["", "> ", "> > "] {
        let source = format!("> > [!NOTE] Header\n{prefix}body\n> # Outer");
        let app = editor(&source);
        assert_eq!(
            callout_rows(&app),
            vec![
                ("Header".into(), Note, true, false),
                ("body".into(), Note, false, true)
            ],
            "{source}"
        );
        assert_eq!(app.text(), source);
    }
}
