//! Exercise the same rich layout policy as the Win32 host. The unrestricted
//! layout remains an independent oracle for each materialized visual line.
use kern_shell::TabbedMetrics;
use kern_view::{BlockIndex, Caret, Command, EditorState, Layout, MockMetrics, Motion, Reveal};

type Editor = EditorState<TabbedMetrics<MockMetrics>>;

fn large() -> String {
    let mut text = String::new();
    for n in 0..320 {
        text.push_str(&format!(
            "# Heading {n}\n\nA **long** paragraph 한글🙂 with [a link][ref] and `code`. \
             It wraps onto another line at the test column width.\n\n\
             - [x] task {n}\n- plain {n}\n\n> quote\n\n\
             ```rust\nfn test_{n}() {{}}\n```\n\n"
        ));
    }
    text.push_str("[ref]: https://example.org\n\nLast page");
    text
}

fn editor(text: &str) -> Editor {
    Editor::new(
        BlockIndex::new(text),
        360.,
        220.,
        TabbedMetrics::new(MockMetrics::monospace(), 4).with_document_layout(),
    )
}

fn exact_on_screen(state: &Editor) {
    state.assert_invariants();
    let layout = state.layout();
    let viewport = state.viewport();
    let reference = Layout::build_with_inset(
        state.index(),
        state.width(),
        *state.metrics(),
        Reveal::caret(state.caret().offset),
        state.inset(),
    );
    assert!(!viewport.lines.is_empty());
    for i in viewport.lines {
        let actual = layout.line(i).expect("visible line loaded");
        let block = &reference.blocks()[actual.block];
        let expected = &reference.lines()[block.lines.start + actual.line];
        assert_eq!(actual.source, expected.source);
        assert_eq!(actual.content_source, expected.content_source);
        assert_eq!(actual.x, expected.x);
        assert_eq!(actual.width, expected.width);
        assert_eq!(actual.baseline, expected.baseline);
        // The two absolute origins can differ by a fractional pixel.
        let rounding = f32::EPSILON * (actual.y + expected.y + actual.height + expected.height);
        assert!(
            (actual.height - expected.height).abs() <= rounding,
            "{actual:?} vs {expected:?}"
        );
        let a = state.line_stops(i).unwrap();
        let b = reference
            .line_stops(block.lines.start + actual.line)
            .unwrap();
        assert_eq!(a.len(), b.len());
        for (a, b) in a.stops().iter().zip(b.stops()) {
            assert_eq!((a.source, a.x, a.affinity), (b.source, b.x, b.affinity));
            assert_eq!(
                a.display - actual.display.start,
                b.display - expected.display.start
            );
        }
    }
    assert!(state.caret_rect().is_some());
    assert!(state.resident_blocks() <= 384);
}

#[test]
fn bounded_work_for_open_navigation_edit_reflow_and_mode_change() {
    let text = large();
    let mut state = editor(&text);
    assert!(state.layout().block_count() > 1800);
    assert!(state.resident_blocks() < 100);
    exact_on_screen(&state);
    for n in 0..100 {
        state.scroll_to(((n * 47) % 101) as f32 / 100. * state.document_height());
        for i in state.viewport().lines {
            assert!(state.layout().line(i).is_some(), "missing page at step {n}");
        }
        assert!(state.resident_blocks() <= 384);
    }
    state.scroll_to(f32::INFINITY);
    assert_eq!(state.viewport().lines.end, state.layout().line_count());
    exact_on_screen(&state);
    state.apply(Command::Move(Motion::PageDown));
    assert!(
        state.caret().offset > 0,
        "page motion follows offscreen insertion point"
    );
    state.set_caret(Caret::before(text.find("paragraph 한글").unwrap()));
    state.scroll_to(f32::INFINITY);
    state.set_source_mode(true);
    exact_on_screen(&state);
    assert!(state.scroll() > 0.9 * state.document_height());
    state.set_source_mode(false);
    exact_on_screen(&state);
    let at = text.rfind("paragraph 한글").unwrap();
    state.set_caret(Caret::before(at));
    state.apply(Command::Insert("값🙂".into()));
    assert_eq!(&state.text()[at..at + "값🙂".len()], "값🙂");
    state.apply(Command::Enter);
    exact_on_screen(&state);
    state.set_width(215.);
    exact_on_screen(&state);
    state.apply(Command::Undo);
    state.apply(Command::Undo);
    assert_eq!(state.text(), text);
    exact_on_screen(&state);
}

#[test]
fn edits_rebase_resident_suffix_and_reference_resolution() {
    let text = large();
    let mut state = editor(&text);
    let tail = text.rfind("long").unwrap();
    // After the hidden opening asterisks the label starts at the larger preimage.
    state.set_selection_ends(Caret::after(tail), Caret::before(0));
    let original = state.selected_source();
    assert_eq!(original, text[..tail]);
    assert!(state.selected_display_text().contains("Heading 319"));
    state.set_caret(Caret::before(0));
    for insertion in ["한🙂", "\n\n# Inserted\n\n", "[ref]: /other\n\n"] {
        state.apply(Command::Insert(insertion.to_string()));
        state.scroll_to(f32::INFINITY);
        exact_on_screen(&state);
        state.apply(Command::Undo);
        assert_eq!(state.text(), text);
        state.scroll_to(f32::INFINITY);
        exact_on_screen(&state);
    }
    state.apply(Command::SelectAll);
    state.apply(Command::DeleteSelection);
    assert!(state.text().is_empty());
    state.assert_invariants();
    state.apply(Command::Undo);
    assert_eq!(state.text(), text);
    exact_on_screen(&state);
}

#[test]
fn anchored_scroll_survives_eviction_and_large_reflow() {
    let text = format!(
        "{}{}",
        "x\n\n".repeat(1500),
        "wide words go here and wrap on small monitors\n\n".repeat(1500)
    );
    let mut state = editor(&text);
    let source = text.len() - 900;
    state.set_caret(Caret::before(source));
    let top = |s: &Editor| {
        let layout = s.layout();
        let line = layout.line(s.viewport().lines.start).unwrap();
        (line.source.start, s.scroll() - s.line_y(line.y))
    };
    let anchored = top(&state);
    let y = state.scroll();
    for i in 0..45 {
        state.scroll_to(i as f32 * 440.);
    }
    state.scroll_to(y);
    let returned = top(&state);
    assert_eq!(returned.0, anchored.0);
    assert!((returned.1 - anchored.1).abs() < 0.01);
    state.set_width(120.);
    assert!(state.caret_rect().unwrap().y >= state.scroll() - 0.01);
    for motion in [
        Motion::Up,
        Motion::Left,
        Motion::PageUp,
        Motion::PageDown,
        Motion::Down,
    ] {
        state.apply(Command::Move(motion));
        state.assert_invariants();
    }
    exact_on_screen(&state);
}

#[test]
fn paste_in_an_empty_window_promotes_before_layout() {
    let text = large();
    let mut state = editor("");
    state.apply(Command::Insert(text.clone()));
    assert_eq!(state.text(), text);
    assert!(state.resident_blocks() < 100);
    exact_on_screen(&state);
    state.apply(Command::Undo);
    assert_eq!(state.text(), "");
    state.apply(Command::Redo);
    exact_on_screen(&state);
    assert_eq!(state.text(), text);
}

#[test]
fn candidate_counts_follow_definition_removal_and_container_changes() {
    let mut index = BlockIndex::new("Hi\n\n```\n[a]: ref\n```\n\n[b]: foo\n");
    assert!(index.has_definition_candidates());
    for (from, to) in [
        ("[b]: foo", "[b]"),
        ("```\n", ""),
        ("[a]", "a"),
        ("a: ref", "[x]: new"),
        ("[x]: new", "title"),
    ] {
        let text = index.text_buffer().to_string();
        let at = text.find(from).unwrap();
        let before: Vec<_> = index
            .blocks()
            .iter()
            .filter(|b| b.may_affect_definitions())
            .map(|b| (b.id, b.content_hash))
            .collect();
        index.apply_edit(at..at + from.len(), to);
        let fresh = BlockIndex::new(&index.text_buffer().to_string());
        assert_eq!(
            index.has_definition_candidates(),
            fresh.has_definition_candidates()
        );
        assert_eq!(
            index.last_definition_context_changed(),
            before.into_iter().ne(index
                .blocks()
                .iter()
                .filter(|b| b.may_affect_definitions())
                .map(|b| (b.id, b.content_hash)))
        );
        assert_eq!(index.definitions().len(), fresh.definitions().len());
    }
}
