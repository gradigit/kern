//! Exercise the document geometry used by the native window with deterministic
//! metrics, including paint/hit testing and incremental reflow.
use kern_layout::{Layout, Rect};
use kern_shell::{
    App, BlockPaint, Event, ImageMetrics, ImageStore, MouseEvent, MouseKind, TabbedMetrics,
};
use kern_view::{Key, KeyEvent, MockMetrics, Modifiers, TextMetrics};

type Editor = App<ImageMetrics<TabbedMetrics<MockMetrics>>>;

fn editor(text: &str) -> Editor {
    let metrics = ImageMetrics::new(
        TabbedMetrics::new(MockMetrics::monospace(), 4).with_document_layout(),
        ImageStore::new(),
    );
    App::from_text(metrics, text, 520.0, 1000.0)
}

fn check_layout(app: &Editor) {
    let state = app.state();
    let fresh = Layout::build_with_inset(
        state.index(),
        state.width(),
        state.metrics().clone(),
        state.reveal(),
        state.inset(),
    );
    let layout = state.layout();
    assert_eq!(layout.lines().collect::<Vec<_>>(), fresh.lines());
    for i in 0..fresh.lines().len() {
        assert_eq!(layout.line_stops(i), fresh.line_stops(i), "line {i}");
        assert_eq!(
            layout.cell_lines(i).map(|c| c.collect::<Vec<_>>()),
            fresh.cell_lines(i).map(|c| c.collect::<Vec<_>>()),
            "cells of line {i}"
        );
    }
}

fn tasks(app: &Editor) -> Vec<(Rect, usize, bool)> {
    app.paint_plan()
        .lines
        .iter()
        .flat_map(|line| &line.markers)
        .filter_map(|marker| {
            if let BlockPaint::Task {
                rect,
                offset,
                checked,
            } = *marker
            {
                Some((rect, offset, checked))
            } else {
                None
            }
        })
        .collect()
}

fn click(app: &mut Editor, rect: Rect) {
    for kind in [MouseKind::Down, MouseKind::Up] {
        app.handle(Event::Mouse(MouseEvent {
            kind,
            x: rect.x + rect.width / 2.0,
            y: rect.y + rect.height / 2.0,
            modifiers: Modifiers::NONE,
        }));
    }
}

fn shortcut(app: &mut Editor, key: char) {
    app.handle(Event::Key(
        KeyEvent::new(Key::Char(key)).with(Modifiers::CTRL),
    ));
}

#[test]
fn document_headings_lists_quotes_and_rules_use_the_same_geometry_on_reflow() {
    let mut app = editor("# Title\n\n## Topic\n\nBody\n\n- item\n  - nested item with **long text**\n\n7. order\n\n> quote\n\n---\n");
    let plan = app.paint_plan();
    let lines = &plan.lines;
    let find = |text: &str| {
        lines
            .iter()
            .find(|l| l.runs.iter().any(|run| run.text.contains(text)))
            .unwrap()
    };
    let title = find("Title");
    let topic = find("Topic");
    let body = find("Body");
    assert!(title.x >= app.state().metrics().line_height());
    assert_eq!(title.runs[0].shape.heading, 1);
    assert_eq!(topic.runs[0].shape.heading, 2);
    assert!(title.height > topic.height && topic.height > body.height);
    let item = find("item");
    assert!(item.x > title.x && find("nested").x > item.x);
    assert!(matches!(&item.markers[..], [BlockPaint::List { label, .. }] if label == "•"));
    assert!(
        matches!(&find("order").markers[..], [BlockPaint::List { label, .. }] if label == "7.")
    );
    assert!(
        matches!(&find("quote").markers[..], [BlockPaint::Quote { bar, fill: Some(fill) }] if bar.height > bar.width && fill.x > bar.x)
    );
    assert!(lines
        .iter()
        .any(|l| matches!(&l.markers[..], [BlockPaint::Rule(r)] if r.width > r.height)));
    check_layout(&app);
    for width in [155.0, 87.0, 480.0, 800.0] {
        app.handle(Event::Resize {
            width,
            height: 1000.0,
        });
        check_layout(&app);
    }
}

#[test]
fn clicking_a_rebased_task_is_one_undoable_edit_and_preserves_selection() {
    let mut app = editor("Intro\n\n- [X] done\n- [ ] second task\n");
    app.handle(Event::Text("한글🙂 ".into()));
    let before = app.text();
    let selection = app.state().selection();
    let boxes = tasks(&app);
    assert_eq!(boxes.len(), 2);
    assert!(boxes[0].2 && !boxes[1].2);
    assert_eq!(boxes[1].1, before.find("[ ]").unwrap() + 1);
    click(&mut app, boxes[1].0);
    assert_eq!(app.text(), before.replace("[ ]", "[x]"));
    assert_eq!(app.state().selection(), selection);
    assert!(tasks(&app)[1].2);
    check_layout(&app);
    shortcut(&mut app, 'z');
    assert_eq!(app.text(), before);
    assert_eq!(tasks(&app), boxes);
    shortcut(&mut app, 'y');
    assert!(tasks(&app)[1].2);
    click(&mut app, boxes[0].0);
    assert_eq!(
        app.text(),
        before.replace("[ ]", "[x]").replace("[X]", "[ ]")
    );
    check_layout(&app);
}

#[test]
fn clicking_a_task_off_the_carets_screen_keeps_the_page_in_place() {
    let mut app = editor(&format!("Intro\n\n{}", "- [ ] task\n".repeat(60)));
    app.handle(Event::Resize {
        width: 240.0,
        height: 200.0,
    });
    app.handle(Event::Wheel(400.0));
    let scroll = app.state().scroll();
    assert!(scroll > 200.0);
    let (_, offset, _) = tasks(&app)[2];
    let rect = tasks(&app)[2].0;
    assert!(app.has_action_at_point(rect.x + 1.0, rect.y + 1.0));
    assert!(!app.has_action_at_point(rect.x - 1.0, rect.y + 1.0));
    assert!(!app.has_action_at_point(rect.x, app.state().viewport_height()));
    click(&mut app, rect);
    assert!(app.is_dirty());
    assert_eq!(app.text().as_bytes()[offset], b'x');
    assert_eq!(app.state().scroll(), scroll);
}

#[test]
fn settings_rebuild_document_layout_and_apply_the_indent_width_to_multi_line_edits() {
    let mut app = editor("Intro\n\n## Plan\n\n- [ ] Item\n");
    let before = app.state().inset();
    let mut config = app.config().clone();
    config.tab_width = 2;
    config.font_size = 24.0;
    app.handle(Event::SettingsChanged(config));
    assert!(app.state().inset() > before);
    assert_eq!(tasks(&app).len(), 1);
    check_layout(&app);
    // In the rendered view a list command affects just the list paragraphs.
    shortcut(&mut app, 'a');
    app.handle(Event::Key(KeyEvent::new(Key::Tab)));
    assert_eq!(app.text(), "Intro\n\n## Plan\n\n  - [ ] Item\n");
    app.handle(Event::Key(KeyEvent::new(Key::Tab).with(Modifiers::SHIFT)));
    assert_eq!(app.text(), "Intro\n\n## Plan\n\n- [ ] Item\n");
    check_layout(&app);
    // Source indentation continues to use the configured width on every line.
    app.state_mut().set_source_mode(true);
    shortcut(&mut app, 'a');
    app.handle(Event::Key(KeyEvent::new(Key::Tab)));
    assert_eq!(app.text(), "  Intro\n  \n  ## Plan\n  \n  - [ ] Item\n");
    app.handle(Event::Key(KeyEvent::new(Key::Tab).with(Modifiers::SHIFT)));
    assert_eq!(app.text(), "Intro\n\n## Plan\n\n- [ ] Item\n");
    check_layout(&app);
}

#[test]
fn code_header_copies_only_the_body_and_leaves_the_document_and_caret_alone() {
    for (fence, expected) in [
        (
            "~~~~rust extra\nfn main() {}\n~~~\n~~~~\n",
            "fn main() {}\n~~~\n",
        ),
        ("~~~rust\n한글🙂\n  ~~~~~\n", "한글🙂\n"),
        ("~~~rust\nopen", "open"),
        ("~~~rust\n~~~", ""),
    ] {
        let text = format!("intro\n\n{fence}");
        let mut app = editor(&text);
        let selection = app.state().selection();
        let y = app
            .state()
            .layout()
            .line_at_source(text.find("~~~").unwrap())
            .unwrap();
        let y = app.state().layout().line(y).unwrap().bottom() - 1.;
        let hover = app.code_at_point(160., y).unwrap();
        app.set_code_hover(Some(hover));
        let plan = app.paint_plan();
        let copy = plan
            .lines
            .iter()
            .flat_map(|l| &l.markers)
            .find_map(|m| match m {
                BlockPaint::CodeHeader { language, copy, .. } => {
                    assert_eq!(language, "rust");
                    Some(*copy)
                }
                _ => None,
            })
            .expect("code header");
        assert!(app.has_action_at_point(copy.x + 1.0, copy.y + 1.0));
        let effects = app.handle(Event::Mouse(MouseEvent {
            kind: MouseKind::Down,
            x: copy.x + copy.width * 0.75,
            y: copy.y + copy.height / 2.0,
            modifiers: Modifiers::NONE,
        }));
        let copied = effects.iter().find_map(|e| match e {
            kern_shell::Effect::SetCodeClipboard { text: body, .. } => Some(body.as_str()),
            _ => None,
        });
        assert_eq!(
            copied,
            (!expected.is_empty()).then_some(expected),
            "{fence:?}"
        );
        assert_eq!(app.state().selection(), selection);
        assert_eq!(app.text(), text);
        assert!(!app.is_dirty());
    }
}

#[test]
fn table_columns_align_when_they_fit_and_recover_after_wrapping() {
    let source =
        "Intro\n\n| Item | Status |\n| --- | --- |\n| a | open |\n| longer label | done |\n";
    let mut app = editor(source);
    let check_columns = |app: &Editor| {
        let plan = app.paint_plan();
        let run_for = |text| {
            plan.lines
                .iter()
                .flat_map(|l| &l.runs)
                .find(|r| r.text.trim() == text)
                .unwrap()
        };
        assert_eq!(run_for("Status").x, run_for("open").x);
        assert_eq!(run_for("open").x, run_for("done").x);
        for text in [" Status ", " open ", " done "] {
            let start = app.text().find(text).unwrap();
            let caret = app.state().layout().caret_rect(start).unwrap();
            assert_eq!(caret.x, run_for(text.trim()).x, "{text:?}");
            let point = kern_layout::Point::new(caret.x + 0.1, caret.y + caret.height / 2.0);
            assert_eq!(app.state().layout().offset_at_point(point), Some(start));
        }
        check_layout(app);
    };
    check_columns(&app);
    app.handle(Event::Text("한글🙂 ".into()));
    check_columns(&app);
    app.handle(Event::Resize {
        width: 95.0,
        height: 1000.0,
    });
    check_layout(&app);
    app.handle(Event::Resize {
        width: 490.0,
        height: 1000.0,
    });
    check_columns(&app);
}

#[test]
fn table_layout_respects_literal_pipes_and_never_changes_source() {
    for cell in ["plain", "a\\|b", "`a|b`", "**한글**"] {
        let source = format!("Intro\n\n| Item | Status |\n| --- | --- |\n| {cell} | open |\n| longer label | done |\n");
        let app = editor(&source);
        let plan = app.paint_plan();
        let columns = plan
            .lines
            .iter()
            .flat_map(|l| &l.runs)
            .filter(|r| matches!(r.text.trim(), "open" | "done"))
            .map(|r| r.x)
            .collect::<Vec<_>>();
        assert_eq!(columns.len(), 2);
        assert_eq!(columns[0], columns[1], "{cell:?}");
        assert_eq!(app.text(), source);
        check_layout(&app);
    }
}

fn visible_caret(app: &Editor) -> Rect {
    let carets: Vec<_> = app
        .paint_plan()
        .lines
        .iter()
        .filter_map(|l| l.caret)
        .collect();
    assert_eq!(carets.len(), 1, "{:?}", app.text());
    carets[0]
}

#[test]
fn enter_moves_the_caret_immediately_and_composes_at_the_new_origin() {
    for text in ["hello", "# Title", "한글🙂", ""] {
        let mut app = editor(text);
        app.handle(Event::Key(KeyEvent::new(Key::End).with(Modifiers::CTRL)));
        let prev = visible_caret(&app);
        app.handle(Event::Key(KeyEvent::new(Key::Enter)));
        let next = visible_caret(&app);
        assert!(next.y >= prev.bottom(), "{text:?} {prev:?} {next:?}");
        assert_eq!(next.x, app.state().inset());
        assert_eq!(
            app.source_offset_at(next.x, next.y + 2.0),
            Some(app.text().len())
        );
        app.handle(Event::Composition(kern_shell::CompositionEvent::Update(
            "글".into(),
        )));
        let plan = app.paint_plan();
        let row = plan.lines.iter().find(|l| l.composition.is_some()).unwrap();
        assert_eq!(row.caret, Some(next));
        assert_eq!(row.composition.as_ref().unwrap().x, next.x);
        app.handle(Event::Composition(kern_shell::CompositionEvent::Commit(
            "글".into(),
        )));
        assert_eq!(app.text(), format!("{text}\n\n글"));
        assert!((visible_caret(&app).y - next.y).abs() < 0.01);
        shortcut(&mut app, 'z');
        assert_eq!(visible_caret(&app), next);
        shortcut(&mut app, 'z');
        assert_eq!(app.text(), text);
        assert_eq!(visible_caret(&app), prev);
    }
}

#[test]
fn an_empty_paragraph_between_blocks_shifts_paint_and_hit_testing_together() {
    let mut app = editor("top\n\n- [ ] task");
    app.handle(Event::Key(KeyEvent::new(Key::End)));
    let before = tasks(&app)[0].0;
    app.handle(Event::Key(KeyEvent::new(Key::Enter)));
    let rect = tasks(&app)[0].0;
    assert!(rect.y > before.y);
    assert!(visible_caret(&app).bottom() <= rect.y);
    click(&mut app, rect);
    assert_eq!(app.text(), "top\n\n\n\n- [x] task");
    app.handle(Event::Text("middle".into()));
    assert_eq!(app.text(), "top\n\nmiddle\n\n- [x] task");
    assert!((tasks(&app)[0].0.y - rect.y).abs() < 0.01);
}

#[test]
fn blank_paragraphs_stay_visible_at_the_viewport_edge() {
    let mut app = editor(&"a\n\n".repeat(10));
    app.handle(Event::Resize {
        width: 150.0,
        height: 95.0,
    });
    app.handle(Event::Key(KeyEvent::new(Key::End).with(Modifiers::CTRL)));
    for _ in 0..8 {
        let scroll = app.state().scroll();
        app.handle(Event::Key(KeyEvent::new(Key::Enter)));
        assert!(app.state().scroll() > scroll);
        assert!(visible_caret(&app).bottom() <= app.state().viewport_height() + 0.01);
        app.state().assert_invariants();
        assert_eq!(app.scroll_metrics().max, app.document_height());
    }
    let tail = app.text().len();
    app.handle(Event::Key(KeyEvent::new(Key::Home)));
    assert_eq!(app.state().caret().offset, tail);
    app.handle(Event::Key(KeyEvent::new(Key::Up)));
    assert!(app.state().caret().offset < tail);
    app.state().assert_invariants();
}

#[test]
fn multiple_empty_paragraphs_keep_their_positions_across_navigation_and_reopening() {
    for start in ["", "hello", "한글🙂", "# Title"] {
        let mut app = editor(start);
        app.handle(Event::Key(KeyEvent::new(Key::End).with(Modifiers::CTRL)));
        let mut rows = Vec::new();
        for _ in 0..4 {
            app.handle(Event::Key(KeyEvent::new(Key::Enter)));
            rows.push((app.text().len(), visible_caret(&app)));
        }
        app.handle(Event::Text("end".into()));
        assert!((visible_caret(&app).y - rows.pop().unwrap().1.y).abs() < 0.01);
        let height = app.document_height();
        assert_eq!(editor(&app.text()).document_height(), height);
        for &(offset, rect) in rows.iter().rev() {
            app.handle(Event::Key(KeyEvent::new(Key::Up)));
            assert_eq!(visible_caret(&app), rect);
            assert_eq!(app.state().caret().offset, offset);
            assert_eq!(app.document_height(), height);
        }
        for &(offset, rect) in rows.iter().skip(1) {
            app.handle(Event::Key(KeyEvent::new(Key::Down)));
            assert_eq!(app.state().caret().offset, offset);
            assert_eq!(visible_caret(&app), rect);
        }
        for &(offset, rect) in &rows {
            click(&mut app, rect);
            assert_eq!(app.state().caret().offset, offset);
            assert_eq!(visible_caret(&app), rect);
            app.handle(Event::Text("中".into()));
            assert!((visible_caret(&app).y - rect.y).abs() < 0.01);
            shortcut(&mut app, 'z');
            assert_eq!(app.document_height(), height);
        }
    }
}

#[test]
fn incremental_paragraph_geometry_matches_a_reopen_after_local_and_bulk_edits() {
    let mut app = editor(&"line\n\n\n\n한글\n\n".repeat(72));
    let mut seed = 8123u64;
    for step in 0..160 {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        let buffer = app.state().index().text_buffer();
        let pos = buffer.char_to_byte((seed >> 16) as usize % (buffer.len_chars() + 1));
        app.state_mut().set_caret(kern_view::Caret::before(pos));
        match seed % 8 {
            0 => shortcut(&mut app, 'z'),
            1 => {
                app.handle(Event::Key(KeyEvent::new(Key::Delete)));
            }
            2 => {
                app.handle(Event::Key(KeyEvent::new(Key::Backspace)));
            }
            3 => {
                app.handle(Event::Text("\n\nnew\n\n\n\nrow\n".into()));
            }
            4 => {
                app.handle(Event::Text("한🙂".into()));
            }
            5 => {
                app.handle(Event::Key(KeyEvent::new(Key::Enter).with(Modifiers::SHIFT)));
            }
            _ => {
                app.handle(Event::Key(KeyEvent::new(Key::Enter)));
            }
        }
        app.state().assert_invariants();
        let mut fresh = editor(&app.text());
        fresh.state_mut().set_caret(app.state().caret());
        assert_eq!(
            app.document_height(),
            fresh.document_height(),
            "step {step}"
        );
        assert_eq!(
            app.state().caret_rect(),
            fresh.state().caret_rect(),
            "step {step}"
        );
        for n in 0..17 {
            let y = app.document_height() * n as f32 / 17.0;
            assert_eq!(
                app.state().layout_y(y),
                fresh.state().layout_y(y),
                "step {step} at {y}"
            );
            assert_eq!(
                app.state().blank_offset_at(y),
                fresh.state().blank_offset_at(y),
                "step {step} at {y}"
            );
        }
    }
}

#[test]
fn task_forms_render_and_toggle_at_the_same_source_locations() {
    for prefix in [
        "", "  ", "# ", "## ", "### ", "#### ", "##### ", "###### ", "- ", "+ ", "* ", "7. ",
        "2) ", "> ", "> - ",
    ] {
        for marker in ["[]", "[ ]", "[X]", "[x]"] {
            let source = format!("Intro\n\n{prefix}{marker} **한글** test\n\n끝");
            let checked = matches!(marker, "[x]" | "[X]");
            let mut app = editor(&source);
            let boxes = tasks(&app);
            assert_eq!(boxes.len(), 1, "{source:?}");
            let (rect, pos, painted) = boxes[0];
            assert_eq!(painted, checked);
            assert_eq!(pos, source.find('[').unwrap() + 1);
            let plan = app.paint_plan();
            let row = plan
                .lines
                .iter()
                .find(|l| l.runs.iter().any(|r| r.text.contains("한글")))
                .unwrap();
            let level = prefix.bytes().take_while(|&b| b == b'#').count();
            assert_eq!(row.runs[0].shape.heading as usize, level);
            assert!(rect.x >= 0.0 && rect.right() < row.x);
            assert_eq!(
                row.markers
                    .iter()
                    .any(|m| matches!(m,BlockPaint::List {right,..} if *right<rect.x)),
                matches!(prefix, "7. " | "2) "),
                "GFM task {source:?}"
            );
            assert!(row.runs.iter().filter(|run| !run.text.trim().is_empty()).all(|run| matches!(run.style, kern_shell::Style::Text{ strikethrough, .. } if strikethrough == checked)), "{source:?} {:?}", row.runs);
            check_layout(&app);
            click(&mut app, rect);
            let new = if checked { "[ ]" } else { "[x]" };
            assert_eq!(app.text(), source.replacen(marker, new, 1));
            assert_eq!(tasks(&app)[0].2, !checked);
            check_layout(&app);
            shortcut(&mut app, 'z');
            assert_eq!(app.text(), source);
            assert_eq!(tasks(&app), boxes);

            // The automation path receives the source offset of the painted
            // box even for compact, quoted and ordered forms. It must keep
            // the same caret and use the same edit history as a click.
            let selection = app.state().selection();
            app.handle(Event::Accessible(kern_shell::AccessibleAction::ToggleTask(
                pos,
            )));
            assert_eq!(app.text(), source.replacen(marker, new, 1));
            assert_eq!(tasks(&app)[0].2, !checked);
            assert_eq!(app.state().selection(), selection);
            check_layout(&app);
            shortcut(&mut app, 'z');
            assert_eq!(app.text(), source);
            assert_eq!(tasks(&app), boxes);
        }
    }
}

#[test]
fn consecutive_task_lines_reveal_independently_and_rebase_the_later_caret() {
    let source = "Intro\n\n[] first\n[X] completed\nplain\n[ ] 한국어";
    let mut app = editor(source);
    app.state_mut().set_reveal_syntax(true);
    assert_eq!(tasks(&app).len(), 3);
    app.handle(Event::Key(KeyEvent::new(Key::End).with(Modifiers::CTRL)));
    assert_eq!(tasks(&app).len(), 2);
    assert_eq!(app.state().caret().offset, source.len());
    let rect = tasks(&app)[0].0;
    click(&mut app, rect);
    assert_eq!(app.state().caret().offset, source.len() + 1);
    let plan = app.paint_plan();
    let plain = plan
        .lines
        .iter()
        .flat_map(|row| &row.runs)
        .find(|r| r.text.contains("plain"))
        .unwrap();
    assert_eq!(plain.style, kern_shell::Style::PLAIN);
    check_layout(&app);
    shortcut(&mut app, 'z');
    assert_eq!(app.state().caret().offset, source.len());
    assert_eq!(app.text(), source);
}

#[test]
fn inline_links_reference_labels_code_and_tables_do_not_become_tasks() {
    for source in [
        "[x](target) description",
        "[x] reference\n\n[x]: target",
        "## [x](target) link",
        "[x]: https://example.net",
        "[x]word",
        "[]word",
        "\\[ ] literal",
        "`[x] inline`",
        "`before\n[x] inside code\nafter`",
        "    [ ] code",
        "~~~text\n[x] code\n~~~",
        "L | R\n--- | ---\n[x] row | right",
    ] {
        let original = format!("Intro\n\n{source}");
        let app = editor(&original);
        assert!(tasks(&app).is_empty(), "{source:?}");
        assert_eq!(app.text(), original);
        check_layout(&app);
    }
}

#[test]
fn task_continuation_keeps_the_requested_syntax_or_exits_an_empty_item() {
    for (source, expected) in [
        ("[x] one", "[x] one\n[ ] "),
        ("[] one", "[] one\n[] "),
        ("  [X] 끝", "  [X] 끝\n  [ ] "),
        ("- [] item", "- [] item\n- [] "),
        ("2. [] item", "2. [] item\n3. [] "),
        ("[ ] ", ""),
        ("[]", ""),
        ("## [x] done", "## [x] done\n\n"),
        ("[x](url) link", "[x](url) link\n\n"),
        ("[x]: target\n\n[x] ref", "[x]: target\n\n[x] ref\n\n"),
    ] {
        let mut app = editor(source);
        app.handle(Event::Key(KeyEvent::new(Key::End).with(Modifiers::CTRL)));
        app.handle(Event::Key(KeyEvent::new(Key::Enter)));
        assert_eq!(app.text(), expected, "{source:?}");
        check_layout(&app);
        shortcut(&mut app, 'z');
        assert_eq!(app.text(), source);
    }
}

#[test]
fn switching_document_mode_invalidates_cached_task_layout_only_in_the_editor() {
    let source = "Intro\n\n[ ] task\n\n## [X] heading";
    let mut app = editor(source);
    assert_eq!(tasks(&app).len(), 2);
    let old = app.state().metrics().clone();
    let plain = ImageMetrics::new(
        TabbedMetrics::new(MockMetrics::monospace(), 4),
        ImageStore::new(),
    );
    app.state_mut().set_metrics(plain);
    check_layout(&app);
    assert!(tasks(&app).is_empty());
    assert!(app
        .paint_plan()
        .lines
        .iter()
        .flat_map(|line| &line.runs)
        .any(|r| r.text.contains("[ ] task")));
    app.state_mut().set_metrics(old);
    assert_eq!(tasks(&app).len(), 2);
    check_layout(&app);
}

#[test]
fn horizontal_steps_visit_each_rendered_paragraph_once_in_both_directions() {
    for (source, offsets) in [
        ("a\n\nb", vec![0, 1, 3, 4]),
        ("\n\n한\n\n\n\n\n\n끝\n\n", vec![0, 2, 5, 7, 9, 11, 14, 16]),
        ("\n\n\n\n\n\n", vec![0, 2, 4, 6]),
        ("a\n\n\n\nb\n\n\n\n", vec![0, 1, 3, 5, 6, 8, 10]),
        ("a\nb", vec![0, 1, 2, 3]),
    ] {
        let mut app = editor(source);
        app.handle(Event::Key(KeyEvent::new(Key::Home).with(Modifiers::CTRL)));
        for &pos in &offsets {
            assert_eq!(app.state().caret().offset, pos, "right in {source:?}");
            app.handle(Event::Key(KeyEvent::new(Key::Right)));
        }
        for &pos in offsets.iter().rev() {
            assert_eq!(app.state().caret().offset, pos, "left in {source:?}");
            app.handle(Event::Key(KeyEvent::new(Key::Left)));
        }
        app.state().assert_invariants();
    }
}

#[test]
fn deleting_one_paragraph_break_undoes_one_enter_and_leaves_literal_newlines_alone() {
    for (source, start, stop, expected) in [
        ("a\n\nb", 1, 3, "ab"),
        ("한\n\n\n\n끝", 3, 5, "한\n\n끝"),
        ("\n\nb", 0, 2, "b"),
        ("a\n\n", 1, 3, "a"),
        ("a\nb", 1, 2, "ab"),
        ("~~~\na\n\nb\n~~~", 5, 6, "~~~\na\nb\n~~~"),
    ] {
        for (key, at) in [(Key::Backspace, stop), (Key::Delete, start)] {
            let mut app = editor(source);
            app.state_mut().set_caret(kern_view::Caret::before(at));
            app.handle(Event::Key(KeyEvent::new(key)));
            assert_eq!(app.text(), expected, "{source:?} {key:?}");
            shortcut(&mut app, 'z');
            assert_eq!(app.text(), source);
            check_layout(&app);
        }
    }
}

#[test]
fn plain_copy_strips_editor_task_markers_and_markdown_copy_keeps_them() {
    let source = "[ ] one\n[x] two\n\n## [] Heading";
    let mut app = editor(source);
    shortcut(&mut app, 'a');
    assert_eq!(app.state().selected_source(), source);
    let effects = app.handle(Event::Copy);
    let plain = effects
        .iter()
        .find_map(|e| match e {
            kern_shell::Effect::SetClipboard(s) => Some(s),
            _ => None,
        })
        .unwrap();
    assert_eq!(plain, "one\ntwo\n\nHeading");
}

fn toggle_source(app: &mut Editor) {
    let before = app.state().index().is_source();
    let revision = app.state().index().revision();
    let text = app.text();
    let dirty = app.is_dirty();
    let effects = app.handle(Event::Key(
        KeyEvent::new(Key::Char('m')).with(Modifiers::CTRL_SHIFT),
    ));
    assert!(effects.contains(&kern_shell::Effect::Repaint));
    assert_eq!(app.state().index().is_source(), !before);
    assert_eq!(app.title().contains("[Source]"), !before);
    assert_eq!(app.state().index().revision(), revision);
    assert_eq!(app.text(), text);
    assert_eq!(app.is_dirty(), dirty);
    app.state().assert_invariants();
    check_layout(app);
}

#[test]
fn source_view_is_literal_even_for_empty_lines_widgets_and_reference_definitions() {
    for source in [
        "",
        "\n",
        " \t\n  \n",
        "\n\n# Title\n\n",
        "## [x] Todo\n\n\nNext",
        "A **bold** [link][x]\n[x]: https://example.org\n\n\n한글🙂",
        "[a]: /dest\n\n![image](abc.png) and $x^2$\n",
        "~~~mermaid\nflowchart LR\nA-->B\n~~~\n\n> - [ ] *one*",
        "a | b\n---|---\n1 | 2\n\n'   '",
    ] {
        let mut app = editor(source);
        toggle_source(&mut app);
        assert_eq!(app.state().index().blocks().len(), source.lines().count());
        let layout = app.state().layout();
        let displayed = (0..layout.block_count())
            .map(|i| layout.block_display_map(i).unwrap().display_text())
            .collect::<String>();
        assert_eq!(displayed, source, "{source:?}");
        for line in &app.paint_plan().lines {
            assert!(line.markers.is_empty(), "{source:?}");
            assert!(line
                .runs
                .iter()
                .all(|run| run.shape.monospace && !run.shape.bold));
        }
        shortcut(&mut app, 'a');
        assert_eq!(app.state().selected_text(), source);
        toggle_source(&mut app);
        assert_eq!(app.state().selected_source(), source);
        assert!(!app.state().can_undo());
        assert!(!app.state().can_redo());
    }
}

#[test]
fn source_view_keeps_each_newline_a_separate_editable_position() {
    for text in [
        "\n\n",
        "x\n\n\ny\n",
        "a\n\n \n한🙂",
        "[] task\n\n",
        "\n# hello\n",
    ] {
        let mut app = editor(text);
        toggle_source(&mut app);
        app.handle(Event::Key(KeyEvent::new(Key::Home).with(Modifiers::CTRL)));
        let positions: Vec<_> = text
            .char_indices()
            .map(|(i, _)| i)
            .chain(std::iter::once(text.len()))
            .collect();
        for (key, indexes) in [
            (Key::Right, positions.clone()),
            (Key::Left, positions.iter().copied().rev().collect()),
        ] {
            for at in indexes {
                assert_eq!(app.state().caret().offset, at, "{text:?} {key:?}");
                let rect = visible_caret(&app);
                assert_eq!(
                    app.source_offset_at(rect.x, rect.y + 1.0),
                    Some(at),
                    "{text:?}, {at}"
                );
                app.handle(Event::Key(KeyEvent::new(key)));
            }
        }
        for (i, _) in text.match_indices('\n') {
            for (key, at) in [(Key::Delete, i), (Key::Backspace, i + 1)] {
                app.state_mut().set_caret(kern_view::Caret::before(at));
                app.handle(Event::Key(KeyEvent::new(key)));
                let mut expected = text.to_string();
                expected.remove(i);
                assert_eq!(app.text(), expected, "{text:?} {at}");
                check_layout(&app);
                shortcut(&mut app, 'z');
                assert_eq!(app.text(), text);
                check_layout(&app);
            }
        }
    }
}

#[test]
fn source_view_crosses_the_history_boundary_without_mutating_the_buffer() {
    for initial in ["- [x] task", "# 한글", "> quote", "1. item", ""] {
        let mut app = editor(initial);
        app.handle(Event::Key(KeyEvent::new(Key::End).with(Modifiers::CTRL)));
        app.handle(Event::Text("!".into()));
        let caret = app.state().caret();
        toggle_source(&mut app);
        assert_eq!(app.state().caret(), caret);
        app.handle(Event::Key(KeyEvent::new(Key::Enter)));
        assert_eq!(app.text(), format!("{initial}!\n"));
        toggle_source(&mut app);
        shortcut(&mut app, 'z');
        assert_eq!(app.text(), format!("{initial}!"));
        toggle_source(&mut app);
        shortcut(&mut app, 'z');
        assert_eq!(app.text(), initial);
        assert!(!app.is_dirty());
        toggle_source(&mut app);
        shortcut(&mut app, 'y');
        shortcut(&mut app, 'y');
        assert_eq!(app.text(), format!("{initial}!\n"));
        check_layout(&app);
    }
}

#[test]
fn switching_views_and_undo_never_leave_partial_object_selections() {
    use kern_view::Caret;
    for widget in [
        "![alt](pic.png)",
        "$x^2$",
        "$$\nx^2\n\\alpha + b\n$$",
        "![한글🙂](photo.png)",
        "~~~mermaid\nflowchart LR\nA-->B\n~~~",
    ] {
        let initial = format!("left\n\n{widget}\n\nright");
        let start = "left\n\n".len();
        // A diagram owns the LF after its closing fence.
        let block = widget.starts_with("~~~");
        let end = start + widget.len() + usize::from(block);
        for forward in [false, true] {
            let mut app = editor(&initial);
            toggle_source(&mut app);
            // The anchor is a valid text position only in source mode.
            let inside = start
                + widget
                    .find("flowchart")
                    .or_else(|| widget.find("alpha"))
                    .unwrap_or(2);
            let (anchor, head, selected, after) = if forward {
                (
                    Caret::after(inside),
                    Caret::after(initial.len()),
                    start..initial.len(),
                    "left\n\n!",
                )
            } else {
                (
                    Caret::before(inside),
                    Caret::before(0),
                    0..end,
                    if block { "!\nright" } else { "!\n\nright" },
                )
            };
            app.state_mut().set_selection_ends(anchor, head);
            toggle_source(&mut app);
            assert_eq!(app.state().selection().range(), selected, "{initial:?}");
            toggle_source(&mut app);
            app.state_mut().set_selection_ends(anchor, head);
            assert_eq!(app.state().selection().anchor.offset, inside);
            app.handle(Event::Text("!".into()));
            let edited = app.text();
            toggle_source(&mut app);
            shortcut(&mut app, 'z');
            assert_eq!(app.text(), initial);
            app.state().assert_invariants();
            assert_eq!(app.state().selection().range(), selected, "{initial:?}");
            check_layout(&app);
            shortcut(&mut app, 'y');
            assert_eq!(app.text(), edited);
            toggle_source(&mut app);
            shortcut(&mut app, 'z');
            assert_eq!(app.state().selection().anchor.offset, inside);
            shortcut(&mut app, 'y');
            toggle_source(&mut app);
            shortcut(&mut app, 'z');
            app.handle(Event::Text("!".into()));
            assert_eq!(app.text(), after);
            shortcut(&mut app, 'z');
            assert_eq!(app.text(), initial);
            app.state().assert_invariants();
        }
    }
}

#[test]
fn source_view_shares_selection_ime_outline_and_formatting() {
    use kern_view::Caret;
    let text = "# Title\n\nBefore 한글 after\n\n~~~\n# skip\n~~~";
    let mut app = editor(text);
    let start = text.find("한글").unwrap();
    let end = start + "한글".len();
    app.state_mut()
        .set_selection_ends(Caret::before(end), Caret::before(start));
    let selection = app.state().selection();
    toggle_source(&mut app);
    assert_eq!(app.state().selection(), selection);
    shortcut(&mut app, 'b');
    assert_eq!(app.text(), text.replace("한글", "**한글**"));
    shortcut(&mut app, 'b');
    assert_eq!(app.text(), text);
    app.handle(Event::OutlineRequested);
    assert_eq!(app.outline().unwrap().items().len(), 1);
    app.handle(Event::Key(KeyEvent::new(Key::Escape)));
    app.handle(Event::Composition(kern_shell::CompositionEvent::Update(
        "값".to_string(),
    )));
    toggle_source(&mut app);
    assert!(app.state().composition().is_some());
    app.handle(Event::Composition(kern_shell::CompositionEvent::Commit(
        "값".to_string(),
    )));
    assert_eq!(app.text(), text.replace("한글", "값"));
    shortcut(&mut app, 'z');
    toggle_source(&mut app);
    app.open_text("other.md".into(), "### [x] New");
    assert!(app.state().index().is_source());
    assert!(!app.state().can_undo());
    shortcut(&mut app, 'n');
    assert!(app.state().index().is_source());
    assert_eq!(app.text(), "");
    assert!(!app.is_dirty());
}

#[test]
fn switching_views_keeps_the_readers_place_when_the_caret_is_off_screen() {
    let mut app = editor(&format!("Intro\n\n{}", "- [ ] task\n".repeat(150)));
    app.handle(Event::Resize {
        width: 300.0,
        height: 220.0,
    });
    app.handle(Event::Wheel(900.0));
    let top = |app: &Editor| {
        let state = app.state();
        let layout = state.layout();
        let index = layout
            .line_at_y(state.layout_y(state.scroll()).unwrap())
            .unwrap();
        layout.line(index).unwrap().source.start
    };
    let before = top(&app);
    assert!(before > 0);
    for _ in 0..4 {
        toggle_source(&mut app);
        assert_eq!(app.state().caret().offset, 0);
        assert_eq!(top(&app), before);
    }
}

#[test]
fn table_header_and_divider_follow_fitted_columns_and_click_reveals_the_source() {
    for (header, divider, row) in [
        ("| A | B |", "| --- | --- |", "| longer | end |"),
        ("A | B", "---|:---:", "longer | final column"),
    ] {
        let text = format!("Intro\n\n{header}\n{divider}\n{row}\n");
        let mut app = editor(&text);
        app.state_mut().set_reveal_syntax(true);
        let check = |app: &Editor| {
            let layout = app.state().layout();
            let width = layout.table_width(1).unwrap();
            assert!(width > 0.0 && width < layout.content_width());
            let widest = layout
                .lines()
                .filter(|line| line.block == 1)
                .map(|line| line.width)
                .fold(0.0, f32::max);
            assert_eq!(width, widest);
            let plan = app.paint_plan();
            let mut entries = plan.lines.iter().flat_map(|line| &line.markers);
            let Some(BlockPaint::Panel(panel)) = entries.next() else {
                panic!("missing header for {text:?}");
            };
            let Some(BlockPaint::Rule(rule)) = entries.next() else {
                panic!("missing divider for {text:?}");
            };
            assert_eq!(panel.width, width);
            assert_eq!(rule.width, width);
            assert_eq!(panel.x, rule.x);
            let separator = layout.line(2).unwrap();
            assert!(separator.height < app.state().metrics().line_height());
            check_layout(app);
            *rule
        };
        check(&app);
        app.handle(Event::Resize {
            width: 65.0,
            height: 500.0,
        });
        assert!(app.state().layout().table_wraps(1));
        assert!(
            app.state().layout().table_width(1).unwrap() <= app.state().layout().content_width()
        );
        assert!(app.paint_plan().lines.iter().any(|line| line
            .markers
            .iter()
            .any(|m| matches!(m, BlockPaint::TableRow { .. }))));
        check_layout(&app);
        app.handle(Event::Resize {
            width: 520.0,
            height: 500.0,
        });
        let divider_hit = check(&app);
        click(&mut app, divider_hit);
        let range = text.find(divider).unwrap();
        assert!(
            (range..=range + divider.len()).contains(&app.state().caret().offset),
            "caret {:?} missed {divider:?}",
            app.state().caret()
        );
        assert!(
            app.state().layout().line(2).unwrap().height >= app.state().metrics().line_height()
        );
        assert!(!app.is_dirty());
        assert_eq!(text, app.text());
        check_layout(&app);
    }
}

#[test]
fn copy_code_and_enter_on_a_later_page_use_the_entire_fenced_construct() {
    use kern_view::{Caret, Command};
    let body = "fn extra() { println!(\"hello\"); }\n".repeat(4000);
    let doc = format!("```rust\n{body}```\n\nAfter");
    let mut app = editor(&doc);
    let plan = app.paint_plan();
    let headers: Vec<_> = plan
        .lines
        .iter()
        .flat_map(|l| &l.markers)
        .filter_map(|mark| match mark {
            BlockPaint::CodeHeader { language, copy, .. } => {
                assert_eq!(language, "rust");
                Some(*copy)
            }
            _ => None,
        })
        .collect();
    assert_eq!(headers.len(), 1);
    let copy = headers[0];
    let effects = app.handle(Event::Mouse(MouseEvent {
        kind: MouseKind::Down,
        x: copy.x + 1.,
        y: copy.y + 1.,
        modifiers: Modifiers::NONE,
    }));
    assert!(effects
        .iter()
        .any(|effect| matches!(effect,kern_shell::Effect::SetCodeClipboard{text:value,..} if value==&body)));
    let at = doc.match_indices("println").nth(2000).unwrap().0;
    app.state_mut().set_caret(Caret::after(at));
    app.handle(Event::Key(KeyEvent::new(Key::Enter)));
    let mut expected = doc.clone();
    expected.insert(at, '\n');
    assert_eq!(app.text(), expected);
    app.state_mut().apply(Command::Undo);
    assert_eq!(app.text(), doc);
    assert!(app.state().resident_blocks() < 20);
}

#[test]
fn wrapped_cells_keep_both_sides_of_each_soft_boundary_and_rebase_all_stops() {
    use kern_core::Affinity;
    use kern_layout::Point;
    use kern_view::Caret;
    for (head, rule, row) in [
        (
            "| Key | Amount |",
            "| --- | ---: |",
            "| one two three four five six seven eight nine ten | 1200 |",
        ),
        (
            "Key | Amount",
            ":---: | ---:",
            "one two three four five six seven eight nine ten | 7",
        ),
        (
            "| `a|b` | c |",
            "| --- | --- |",
            "| 한글 👩🏽‍💻 e\u{301} English [inline link](target) | 옆 |",
        ),
        (
            r"| A\|B | C |",
            "|---|---|",
            "| **emphasis** and *more words* to wrap |  |",
        ),
        (
            "| A | B |",
            "|---|---|",
            "| tab\ttext\twith many more words | x |",
        ),
    ] {
        let source = format!("intro\n\n{head}\n{rule}\n{row}\n\nend");
        let mut app = editor(&source);
        for w in [210., 255., 189., 355., 270.] {
            app.handle(Event::Resize {
                width: w,
                height: 1300.,
            });
            check_layout(&app);
            let layout = app.state().layout();
            assert!(layout.table_width(1).is_some(), "{row:?} {w}");
            let fresh = Layout::build_with_inset(
                app.state().index(),
                app.state().width(),
                app.state().metrics().clone(),
                app.state().reveal(),
                app.state().inset(),
            );
            if let Some(lines) = layout.cell_lines(3) {
                for cell in lines {
                    let c = &cell.line;
                    let bounds = layout.line(3).unwrap();
                    assert!(
                        c.x >= bounds.x && c.x + c.width <= bounds.x + bounds.width + 0.01,
                        "{c:?} {bounds:?}"
                    );
                    for &x in &[0., c.width * 0.5, c.width] {
                        let point = Point::new(c.x + x, c.y + c.height * 0.6);
                        for affinity in [Affinity::Before, Affinity::After] {
                            let actual = layout.offset_at_point_with(point, affinity);
                            assert_eq!(actual, fresh.offset_at_point_with(point, affinity));
                            let actual = actual.unwrap();
                            assert!((c.source.start..=c.source.end).contains(&actual));
                            assert!(app.text().is_char_boundary(actual));
                            assert_eq!(
                                layout.caret_rect_with(actual, affinity),
                                fresh.caret_rect_with(actual, affinity)
                            );
                        }
                    }
                }
            }
            app.state_mut().set_caret(Caret::before(0));
            app.handle(Event::Text("한🌿".into()));
            check_layout(&app);
        }
    }
}

#[test]
fn wrapped_table_keyboard_mouse_ime_hits_selection_and_find_share_a_baseline() {
    use kern_view::{Caret, Command};
    let source="| Name | Detail | Value |\n| --- | --- | ---: |\n| a | one two three four five six seven eight nine ten [link](test) | 1234 |\n| b | next | 5 |";
    let mut app = editor(source);
    app.handle(Event::Resize {
        width: 300.,
        height: 960.,
    });
    let cells: Vec<_> = app
        .state()
        .layout()
        .cell_lines(2)
        .unwrap()
        .filter(|c| c.column == 1)
        .collect();
    assert!(cells.len() >= 3);
    let start = cells[1].line.source.start;
    let end = cells[1].line.source.end;
    let x = cells[1].line.x;
    let y = cells[1].line.y;
    click(&mut app, Rect::new(x, y, 1., 14.));
    assert_eq!(app.state().caret(), Caret::after(start));
    let old = visible_caret(&app);
    assert_eq!(old.x, x);
    assert!(old.y >= y && old.y < cells[1].line.bottom());
    for (key, pos) in [
        (Key::End, end),
        (Key::Home, start),
        (Key::Down, end),
        (Key::Up, start),
    ] {
        app.handle(Event::Key(KeyEvent::new(key)));
        assert_eq!(app.state().caret().offset, pos, "{key:?}");
        app.state().assert_invariants();
    }
    app.handle(Event::Composition(kern_shell::CompositionEvent::Update(
        "글".into(),
    )));
    let plan = app.paint_plan();
    let comp = plan.lines.iter().find(|l| l.composition.is_some()).unwrap();
    assert_eq!(comp.y, y);
    assert_eq!(comp.composition.as_ref().unwrap().x, x);
    app.handle(Event::Composition(kern_shell::CompositionEvent::Commit(
        "글".into(),
    )));
    let mut expected = source.to_owned();
    expected.insert(start, '글');
    assert_eq!(app.text(), expected);
    app.state_mut().apply(Command::Undo);
    assert_eq!(app.text(), source);
    let link = source.find("link").unwrap();
    let rect = app
        .state()
        .layout()
        .caret_rect_with(link, kern_core::Affinity::After)
        .unwrap();
    assert!(app.link_at_point(rect.x + 1., rect.y + 2.).is_some());
    let before = source.find("one").unwrap();
    let after = source.find("ten").unwrap() + 3;
    app.state_mut()
        .set_selection_ends(Caret::before(before), Caret::before(after));
    let plan = app.paint_plan();
    let selected: Vec<_> = plan
        .lines
        .iter()
        .filter(|l| !l.selection.is_empty())
        .map(|l| l.y)
        .collect();
    assert!(selected.len() > 1);
    app.state_mut().set_caret(Caret::before(before));
    shortcut(&mut app, 'f');
    app.handle(Event::Text(source[before..after].into()));
    let plan = app.paint_plan();
    let hits: Vec<_> = plan
        .lines
        .iter()
        .filter(|l| !l.hits.is_empty())
        .map(|l| l.y)
        .collect();
    assert_eq!(hits, selected);
    assert_eq!(app.text(), source);
}

#[test]
fn table_code_pipe_is_code_in_both_fitted_and_wrapped_rows() {
    let raw="| `a|b` | B |\n| --- | --- |\n| ``c`|d`` | some long plain text to wrap onto the next line |";
    let mut app = editor(raw);
    for w in [900., 285.] {
        app.handle(Event::Resize {
            width: w,
            height: 1000.,
        });
        check_layout(&app);
        let plan = app.paint_plan();
        let text = plan
            .lines
            .iter()
            .flat_map(|l| &l.runs)
            .filter(|r| r.shape.monospace)
            .map(|r| r.text.as_str())
            .collect::<String>();
        assert_eq!(text, "a|bc`|d");
        assert_eq!(app.text(), raw);
    }
}

#[test]
fn wrapped_nested_quotes_keep_their_depth_and_one_fill_per_line() {
    let text = format!("> > {}", "quoted words ".repeat(14));
    let mut app = editor(&text);
    for width in [420.0, 205.0, 130.0] {
        app.handle(Event::Resize {
            width,
            height: 1500.0,
        });
        let plan = app.paint_plan();
        assert!(plan.lines.len() >= 3);
        for l in plan.lines.iter().filter(|line| !line.runs.is_empty()) {
            let [BlockPaint::Quote {
                bar: left,
                fill: Some(fill),
            }, BlockPaint::Quote {
                bar: right,
                fill: None,
            }] = l.markers.as_slice()
            else {
                panic!("lost quote on line {} at {width}", l.line)
            };
            assert!(left.x < fill.x && left.x < right.x && right.x < l.x);
            assert_eq!(left.y, l.y);
            assert_eq!(right.height, l.height);
        }
        check_layout(&app);
    }
}

#[test]
fn task_preferences_change_projection_and_hits_without_touching_document_history() {
    use kern_shell::{CheckboxHitTarget, TaskRendering};
    let text = "# [x] Heading\n\n- [ ] item\n\n3. [x] order\n\n[ ] standalone";
    let mut app = editor(text);
    let rev = app.state().index().revision();
    assert_eq!(tasks(&app).len(), 4);
    let mut config = app.config().clone();
    config.heading_checkboxes = false;
    config.ordered_tasks = false;
    config.task_rendering = TaskRendering::Kern;
    app.handle(Event::SettingsChanged(config.clone()));
    check_layout(&app);
    assert_eq!(tasks(&app).len(), 2);
    assert_eq!(app.text(), text);
    assert_eq!(app.state().index().revision(), rev);
    assert!(!app.state().can_undo());
    let plan = app.paint_plan();
    let display: String = plan
        .lines
        .iter()
        .flat_map(|l| l.runs.iter().map(|r| r.text.as_str()))
        .collect();
    assert!(
        display.contains("[x] Heading") && display.contains("[x] order"),
        "{display:?}"
    );
    let right = plan
        .lines
        .iter()
        .flat_map(|l| &l.markers)
        .find_map(|m| match m {
            BlockPaint::List { label, right } if label == "•" => Some(*right),
            _ => None,
        })
        .unwrap();
    let (task, _, _) = tasks(&app)[0];
    let xy = (right - 1., task.y + task.height / 2.);
    assert!(!app.has_action_at_point(xy.0, xy.1));
    config.checkbox_hit_target = CheckboxHitTarget::Marker;
    app.handle(Event::SettingsChanged(config.clone()));
    assert!(app.has_action_at_point(xy.0, xy.1));
    click(&mut app, Rect::new(xy.0 - 0.5, xy.1 - 0.5, 1., 1.));
    assert_eq!(app.text(), text.replace("[ ] item", "[x] item"));
    shortcut(&mut app, 'z');
    assert_eq!(app.text(), text);
    assert!(!app.is_dirty());
    toggle_source(&mut app);
    assert!(tasks(&app).is_empty());
    toggle_source(&mut app);
    assert_eq!(tasks(&app).len(), 2);
    app.open_text("new.md".into(), "1. [ ] hello");
    assert!(tasks(&app).is_empty());
    app.handle(Event::Key(KeyEvent::new(Key::End).with(Modifiers::CTRL)));
    app.handle(Event::Key(KeyEvent::new(Key::Enter)));
    assert_eq!(app.text(), "1. [ ] hello\n2. ");
    shortcut(&mut app, 'z');
    config.ordered_tasks = true;
    app.handle(Event::SettingsChanged(config));
    assert_eq!(tasks(&app).len(), 1);
    app.handle(Event::Key(KeyEvent::new(Key::End).with(Modifiers::CTRL)));
    app.handle(Event::Key(KeyEvent::new(Key::Enter)));
    assert_eq!(app.text(), "1. [ ] hello\n2. [ ] ");
}

#[test]
fn sparse_task_options_invalidate_both_directions_including_a_retained_projection() {
    let mut app = editor(&"## [ ] Heading\n\n1. [x] task\n\n".repeat(1100));
    app.handle(Event::Resize {
        width: 450.,
        height: 200.,
    });
    assert!(!tasks(&app).is_empty());
    let mode = app.state().index().is_source();
    app.handle(Event::Key(
        KeyEvent::new(Key::Char('m')).with(Modifiers::CTRL_SHIFT),
    ));
    assert_ne!(mode, app.state().index().is_source());
    app.state().assert_invariants();
    let mut config = app.config().clone();
    config.heading_checkboxes = false;
    config.ordered_tasks = false;
    app.handle(Event::SettingsChanged(config.clone()));
    let mode = app.state().index().is_source();
    app.handle(Event::Key(
        KeyEvent::new(Key::Char('m')).with(Modifiers::CTRL_SHIFT),
    ));
    assert_ne!(mode, app.state().index().is_source());
    app.state().assert_invariants();
    assert!(tasks(&app).is_empty());
    app.handle(Event::Key(KeyEvent::new(Key::End).with(Modifiers::CTRL)));
    assert!(tasks(&app).is_empty());
    // The keyboard shortcut also changed the persisted Markdown view.
    assert!(!app.config().source_mode);
    config = app.config().clone();
    config.ordered_tasks = true;
    app.handle(Event::SettingsChanged(config));
    assert!(!tasks(&app).is_empty());
    app.state().assert_invariants();
}

fn math_runs(app: &Editor) -> Vec<(f32, f32, String)> {
    app.paint_plan()
        .lines
        .into_iter()
        .flat_map(|line| {
            line.runs
                .into_iter()
                .filter(|r| r.shape.math)
                .map(move |r| (line.y, r.width, r.text))
        })
        .collect()
}

#[test]
fn equations_wrap_without_splitting_caret_stops_or_graphemes() {
    let expr = "a\u{301}빵+⭐️=".repeat(31) + "\\sqrt{z}";
    let source = format!("${expr}$\n\nTail");
    let mut app = editor(&source);
    let expected = kern_core::normalize_latex(&expr);
    for width in [190., 320., 940., 220.] {
        app.handle(Event::Resize {
            width,
            height: 5000.,
        });
        check_layout(&app);
        let rows = math_runs(&app);
        assert!(rows.len() > 1, "{rows:?}");
        assert_eq!(
            rows.iter().map(|(_, _, s)| s.as_str()).collect::<String>(),
            expected
        );
        assert!(rows
            .iter()
            .all(|(_, w, s)| *w <= width && !s.starts_with(['\u{301}', '\u{fe0f}'])));
        assert!(rows.windows(2).all(|w| w[0].0 < w[1].0));
        let state = app.state();
        let entry = state.layout().line_stops(0).unwrap();
        assert_eq!(
            entry.segments().iter().filter(|s| s.advance > 0.).count(),
            1
        );
        assert_eq!(state.text(), source);
    }
    toggle_source(&mut app);
    assert!(math_runs(&app).is_empty());
    toggle_source(&mut app);
    assert_eq!(
        math_runs(&app)
            .iter()
            .map(|(_, _, s)| s.as_str())
            .collect::<String>(),
        expected
    );
}

#[test]
fn equations_with_explicit_breaks_keep_real_rows_and_rebase_after_typing() {
    let text = "Hello\n\n$$\n\\begin{aligned} a &= b \\\\ x &= y \\end{aligned}\n$$\n\nTail";
    let mut app = editor(text);
    for edit in ["", "앞", "💬"] {
        if !edit.is_empty() {
            app.handle(Event::Text(edit.into()));
        }
        check_layout(&app);
        let rows = math_runs(&app);
        assert_eq!(
            rows.iter().map(|(_, _, s)| s.as_str()).collect::<Vec<_>>(),
            ["a = b", "x = y"]
        );
        assert!(
            (rows[1].0 - rows[0].0 - app.state().metrics().line_height() * 23. / 16.).abs() < 0.01
        );
    }
}

#[test]
fn a_long_equation_only_paints_visible_rows_and_scrolls_to_its_last_symbol() {
    let source = format!("${}\\Omega$\n\nEnd", "a+".repeat(21000));
    let mut app = editor(&source);
    app.handle(Event::Resize {
        width: 320.,
        height: 260.,
    });
    let top = math_runs(&app);
    assert!(!top.is_empty() && top.len() < 22);
    assert!(top[0].2.starts_with("a+"));
    let full = app.state().document_height();
    app.handle(Event::Wheel(full));
    let end = math_runs(&app);
    assert!(
        end.len() < 22 && end.last().is_some_and(|r| r.2.ends_with('Ω')),
        "{end:?}"
    );
    assert_eq!(app.text(), source);
    check_layout(&app);
}

#[test]
fn formulas_wrap_inside_table_columns() {
    let expression = "x+1=".repeat(30) + "a";
    let source = format!("| Name | Value |\n| --- | --- |\n| Cost | ${expression}$ |\n");
    let mut app = editor(&source);
    app.handle(Event::Resize {
        width: 240.,
        height: 1200.,
    });
    check_layout(&app);
    assert!(app.state().layout().table_wraps(0));
    let rows = math_runs(&app);
    assert!(rows.len() > 1);
    assert_eq!(
        rows.iter().map(|(_, _, s)| s.as_str()).collect::<String>(),
        expression
    );
}

#[test]
fn standalone_equations_center_each_row_and_reveal_the_complete_source() {
    use kern_view::Caret;
    let equation = "$$\n\\begin{aligned} x &= y \\\\\n a &= \\alpha + \\beta\\end{aligned}\n$$";
    let source = format!("Intro\n\n{equation}\n\nFirst $$a+b$$ and last $x$.");
    let mut app = editor(&source);
    for width in [270., 880., 1500.] {
        app.handle(Event::Resize {
            width,
            height: 780.,
        });
        check_layout(&app);
        let plan = app.paint_plan();
        let panels: Vec<_> = plan
            .lines
            .iter()
            .flat_map(|l| l.markers.iter())
            .filter_map(|m| match m {
                BlockPaint::Equation(rect) => Some(*rect),
                _ => None,
            })
            .collect();
        assert_eq!(panels.len(), 1, "{panels:?}");
        let panel = panels[0];
        assert!(panel.right() <= width);
        let mut texts = Vec::new();
        for l in &plan.lines {
            for r in &l.runs {
                if r.shape.math_panel {
                    assert!((2. * (r.x - panel.x) + r.width - panel.width).abs() < 0.1);
                    assert!(l.y > panel.y && l.y + l.height < panel.bottom());
                    texts.push(r.text.as_str());
                }
            }
        }
        assert_eq!(texts, ["x = y", "a = α + β"]);
    }
    let i = source.find("alpha").unwrap();
    toggle_source(&mut app);
    app.state_mut()
        .set_selection_ends(Caret::after(i), Caret::after(i));
    app.handle(Event::Key(
        KeyEvent::new(Key::Char('r')).with(Modifiers::CTRL_SHIFT),
    ));
    if app.state().index().is_source() {
        toggle_source(&mut app);
    }
    assert!(app.state().reveal_syntax());
    check_layout(&app);
    assert!(app
        .paint_plan()
        .lines
        .iter()
        .all(|l| l.runs.iter().all(|r| !r.shape.math_panel)));
    assert_eq!(app.text(), source);
}

fn code_headers(app: &Editor) -> Vec<(String, Rect, bool)> {
    app.paint_plan()
        .lines
        .into_iter()
        .flat_map(|l| l.markers)
        .filter_map(|m| match m {
            BlockPaint::CodeHeader {
                language,
                copy,
                copied,
            } => Some((language, copy, copied)),
            _ => None,
        })
        .collect()
}

#[test]
fn code_controls_follow_the_caret_and_hover_independently_without_reflow() {
    use kern_view::Caret;
    use std::time::{Duration, Instant};
    let raw = "# Example\n\nA paragraph.\n\n~~~TypeScript extra\nconst first=1;\n\n~~~\n\n> ~~~rust\n> fn second() {}\n> ~~~\n\nLast";
    let mut app = editor(raw);
    let initial: Vec<_> = app.state().layout().lines().collect();
    assert!(code_headers(&app).is_empty());
    for at in [
        raw.find("const").unwrap(),
        raw.find("\n\n~~~\n").unwrap() + 1,
    ] {
        app.state_mut().set_caret(Caret::before(at));
        assert_eq!(code_headers(&app)[0].0, "TypeScript");
    }
    let first = app.caret_code().unwrap();
    let second = raw.find("second").unwrap();
    let second_line = app.state().layout().caret_rect(second).unwrap();
    let point = (
        second_line.x,
        app.state().line_y(second_line.y) + second_line.height * 0.5,
    );
    let hovered = app.code_at_point(point.0, point.1).unwrap();
    assert_ne!(hovered, first);
    assert!(app.set_code_hover(Some(hovered)));
    assert!(!app.set_code_hover(Some(hovered)));
    let controls = code_headers(&app);
    assert_eq!(controls.len(), 2);
    assert_eq!(controls[1].0, "rust");
    let copy = controls[1].1;
    assert!(copy.bottom() <= point.1);
    assert_eq!(app.code_at_point(copy.x + 1., copy.y + 1.), Some(hovered));
    let sel = app.state().selection();
    let now = Instant::now();
    for (target, expected) in [(hovered, "fn second() {}\n"), (first, "const first=1;\n\n")] {
        let effect = app.handle(Event::CopyCode(target));
        assert!(effect.contains(&kern_shell::Effect::SetCodeClipboard {
            text: expected.into(),
            target
        }));
        assert!(app.code_copied(target, now));
    }
    assert!(code_headers(&app).iter().all(|(_, _, copied)| *copied));
    assert_eq!(
        app.expire_code_feedback(now + Duration::from_millis(990)),
        Some(Duration::from_millis(10))
    );
    assert_eq!(app.expire_code_feedback(now + Duration::from_secs(1)), None);
    assert!(code_headers(&app).iter().all(|(_, _, copied)| !*copied));
    app.set_code_hover(Some(first));
    assert_eq!(code_headers(&app).len(), 1);
    app.set_code_hover(None);
    assert_eq!(app.state().selection(), sel);
    assert_eq!(app.text(), raw);
    assert!(!app.state().can_undo());
    assert_eq!(app.state().layout().lines().collect::<Vec<_>>(), initial);
    app.state_mut()
        .set_selection_ends(Caret::before(second), Caret::after(second + 2));
    assert!(code_headers(&app).is_empty());
    app.handle(Event::Text("new".into()));
    assert!(!app.code_copied(hovered, now));
    assert!(!app
        .handle(Event::CopyCode(hovered))
        .iter()
        .any(|e| matches!(e, kern_shell::Effect::SetCodeClipboard { .. })));
}

#[test]
fn code_controls_reserve_space_and_keep_the_authored_language_at_narrow_widths() {
    use kern_view::Caret;
    let tag = "Language-Longer-Than-Twenty-Four-Characters";
    let raw =
        format!("Heading\n\n  ~~~{tag} info\n  first\n  ~~~\n\n    second\n    third\n\nAfter");
    for width in [150., 340., 520., 1400.] {
        let mut app = editor(&raw);
        app.handle(Event::Resize {
            width,
            height: 1000.,
        });
        for (needle, language, body) in
            [("first", tag, "first\n"), ("second", "", "second\nthird\n")]
        {
            let at = raw.find(needle).unwrap();
            app.state_mut().set_caret(Caret::before(at));
            let caret = app.state().caret_rect().unwrap();
            let controls = code_headers(&app);
            assert_eq!(controls.len(), 1);
            let (label, button, _) = &controls[0];
            assert_eq!(label, language);
            assert!(button.bottom() <= caret.y, "{label} {button:?} {caret:?}");
            assert!(button.x >= 0. && button.right() <= width);
            assert!(app.has_action_at_point(button.x + 1., button.y + 1.));
            let target = app.caret_code().unwrap();
            assert!(app.handle(Event::CopyCode(target)).contains(
                &kern_shell::Effect::SetCodeClipboard {
                    text: body.into(),
                    target
                }
            ));
            check_layout(&app);
        }
        app.state_mut()
            .set_caret(Caret::before(raw.find("\n\nAfter").unwrap() + 1));
        assert!(app.caret_code().is_none(), "blank paragraph after code");
        app.state_mut().set_source_mode(true);
        assert!(code_headers(&app).is_empty());
    }
}
