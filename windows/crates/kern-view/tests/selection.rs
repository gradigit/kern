//! Selection model: setters, normalization, word/line ranges, delete-selection
//! and the per-line selection geometry the paint plan consumes.

mod common;

use common::{assert_valid, state, state_with, state_with_metrics, ShapedMetrics};
use kern_view::{Affinity, Caret, Command, MockMetrics, Motion, Selection, TextMetrics};

fn select(state: &mut kern_view::EditorState, start: usize, end: usize) {
    state.set_selection(Selection::new(Caret::before(start), Caret::before(end)));
}

#[test]
fn markdown_fragments_roundtrip_visible_subselections_in_both_directions() {
    for sample in [
        "Start **one two** end",
        "A ~~하나 둘~~ and *last*.",
        "A [**hello** there](url \"T\") end",
        "One *A **bold** and more* done",
        "앞 ***한글*** 🙂 **two**.",
        "a `code` b [short](target) z",
        "a ![photo](dir/1.jpg) and **tail**",
    ] {
        let mut src = state_with(sample, 520., 325.);
        src.set_reveal_syntax(false);
        let mut points = vec![];
        src.apply(Command::SelectAll);
        src.selected_runs().visit(|at, _, _, s, _| {
            if s == "\u{fffc}" {
                points.push(at);
            } else {
                points.extend(s.char_indices().map(|(i, _)| at + i));
                points.push(at + s.len());
            }
        });
        points.dedup();
        for (i, &start) in points.iter().enumerate() {
            for &end in &points[i + 1..] {
                select(&mut src, start, end);
                let visible = src.selected_display_text();
                if visible.is_empty() {
                    continue;
                }
                let md = src.selected_runs().markdown().unwrap();
                select(&mut src, end, start);
                assert_eq!(src.selected_runs().markdown(), Some(md.clone()));
                // Keep whitespace-only fragments in a paragraph, where
                // the Markdown renderer retains spaces between words.
                let mut dst = state_with(&format!("x {md} y"), 520., 325.);
                dst.apply(Command::SelectAll);
                assert_eq!(
                    dst.selected_display_text(),
                    format!("x {visible} y"),
                    "{sample:?} {start}..{end} copied {md:?}"
                );
            }
        }
    }
}

#[test]
fn selected_markdown_reuses_logical_inline_boundaries_across_pages() {
    let body = "abc한🙂".repeat(10_000);
    let text = format!("before [**{body}**](target \"title\") after");
    let index = kern_core::BlockIndex::interactive_for_layout(&text, false);
    assert!(index.blocks().len() > 10);
    let mut editor = kern_view::EditorState::new(index, 500., 200., MockMetrics::monospace());
    editor.set_reveal_syntax(false);
    let at = text.find("abc").unwrap();
    for (i, j) in [(1, 4000), (1, 9999), (8500, 9500), (1024, 1025)] {
        let unit = "abc한🙂".len();
        let (start, end) = (at + i * unit, at + j * unit);
        select(&mut editor, start, end);
        assert_eq!(
            editor.selected_runs().markdown().unwrap(),
            format!("[**{}**](target \"title\")", &text[start..end])
        );
    }
}

/// Assert the spans tile `range` in source order, stay inside their lines and
/// join up across line boundaries: a line that continues the selection ends at
/// its width and the next one starts at 0.
fn assert_tiles(
    editor: &kern_view::EditorState,
    spans: &[kern_view::LineSelection],
    range: std::ops::Range<usize>,
) {
    assert!(!spans.is_empty());
    let mut position = range.start;
    let mut previous: Option<&kern_view::LineSelection> = None;
    for span in spans {
        assert_eq!(span.source.start, position, "spans tile without a gap");
        position = span.source.end;
        let line = editor.layout().line(span.line).expect("span line exists");
        assert!(
            span.x >= 0.0 && span.width > 0.0,
            "span is drawable: {span:?}"
        );
        assert!(
            span.x + span.width <= line.width + 0.01,
            "span {:?} stays inside line width {}",
            span,
            line.width
        );
        if let Some(previous) = previous {
            if previous.source.end == span.source.start {
                let previous_line = editor.layout().line(previous.line).unwrap();
                assert!(
                    (previous.x + previous.width - previous_line.width).abs() < 0.01,
                    "a continued selection ends its line: {previous:?} vs width {}",
                    previous_line.width
                );
                assert_eq!(span.x, 0.0, "and starts the next at the left edge");
            }
        }
        previous = Some(span);
    }
    assert_eq!(position, range.end, "spans cover the whole selection");
}

#[test]
fn set_selection_orders_the_range_and_keeps_the_head_as_caret() {
    let mut editor = state("alpha beta gamma");
    editor.set_selection(Selection::new(Caret::after(9), Caret::before(3)));
    assert_eq!(editor.selection().range(), 3..9, "the range is normalized");
    assert_eq!(editor.selection().anchor, Caret::after(9));
    assert_eq!(editor.selection().head, Caret::before(3));
    assert_eq!(editor.caret(), editor.selection().head, "caret is the head");
    assert!(!editor.selection().is_collapsed());

    // Setting a selection whose ends meet collapses it.
    select(&mut editor, 4, 4);
    assert!(editor.selection().is_collapsed());
    assert_eq!(editor.selection().range(), 4..4);

    // Ends are normalized to legal caret positions (char boundaries).
    let mut editor = state("é中x");
    editor.set_selection(Selection::new(Caret::before(1), Caret::before(3)));
    assert_eq!(
        editor.selection().range(),
        0..2,
        "byte 1 snaps to 0 (inside é) and 3 to 2 (inside 中)"
    );
    assert_valid(&editor);
}

#[test]
fn select_word_picks_the_run_under_the_offset() {
    let mut editor = state("alpha beta, gamma");
    editor.select_word(0);
    assert_eq!(editor.selection().range(), 0..5, "a word");
    editor.select_word(7);
    assert_eq!(editor.selection().range(), 6..10, "inside a word");
    editor.select_word(5);
    assert_eq!(editor.selection().range(), 5..6, "whitespace run");
    editor.select_word(10);
    assert_eq!(editor.selection().range(), 10..11, "punctuation run");
    let end = editor.byte_len();
    editor.select_word(end);
    assert_eq!(editor.selection().range(), 12..17, "at the end: last run");
    assert_valid(&editor);

    // CJK chars are alphanumeric: one word run. An emoji is not.
    let mut editor = state("中文abc 🙂x");
    editor.select_word(3);
    assert_eq!(editor.selection().range(), 0..9, "CJK letters are a word");
    editor.select_word(10);
    assert_eq!(
        editor.selection().range(),
        10..14,
        "the emoji is its own run"
    );
}

#[test]
fn select_line_includes_the_break() {
    let mut editor = state("one\ntwo\nthree");
    editor.select_line(5);
    assert_eq!(editor.selection().range(), 4..8, "line two plus its break");
    editor.select_line(0);
    assert_eq!(editor.selection().range(), 0..4);
    editor.select_line(10);
    assert_eq!(
        editor.selection().range(),
        8..13,
        "the last line has no break"
    );
    assert_valid(&editor);

    // CRLF is one line break.
    let mut editor = state("a\r\nb");
    editor.select_line(0);
    assert_eq!(editor.selection().range(), 0..3);
}

#[test]
fn delete_selection_is_one_undoable_edit() {
    let mut editor = state("hello world");
    let before = editor.history().undo_len();
    select(&mut editor, 0, 5);
    let outcome = editor.apply(Command::DeleteSelection);
    assert!(outcome.document_changed && outcome.selection_changed);
    assert_eq!(editor.text(), " world");
    assert_eq!(editor.history().undo_len(), before + 1, "one undo step");
    assert!(editor.selection().is_collapsed());
    assert_eq!(editor.caret().offset, 0);
    editor.apply(Command::Undo);
    assert_eq!(editor.text(), "hello world");

    // Collapsed: a no-op that does not add a history step.
    editor.set_caret(Caret::before(3));
    let steps = editor.history().undo_len();
    editor.apply(Command::DeleteSelection);
    assert_eq!(editor.text(), "hello world");
    assert_eq!(editor.history().undo_len(), steps);
    assert_valid(&editor);
}

#[test]
fn selected_text_is_the_display_payload() {
    let mut editor = state("a *em* b\n");
    select(&mut editor, 0, 8);
    assert_eq!(editor.selected_text(), "a em b");
    assert_eq!(editor.selected_text(), editor.selected_display_text());
    select(&mut editor, 3, 3);
    assert_eq!(editor.selected_text(), "");
}

#[test]
fn selection_lines_tile_the_selection_across_soft_wraps() {
    // 8 px per char at width 80: ten chars per visual line.
    let text = "the quick brown fox jumps over the lazy dog";
    let mut editor = state_with(text, 80.0, 400.0);
    let start = 4; // inside "quick"
    let end = text.len() - 4; // inside "lazy"
    select(&mut editor, start, end);
    let span_count = editor.layout().line_count();
    let lines = editor.selection_lines(0..span_count);
    assert!(lines.len() > 2, "the selection crosses wraps: {lines:?}");
    assert_tiles(&editor, &lines, start..end);

    // First line: from the selection start's x to the line end.
    let first = &lines[0];
    let first_line = editor.layout().line(first.line).unwrap();
    let start_x = editor
        .layout()
        .caret_rect_with(start, Affinity::Before)
        .unwrap()
        .x;
    assert_eq!(first.x, start_x);
    assert_eq!(first.width, first_line.width - start_x);

    // Last line: from the left edge to the selection end's x.
    let last = lines.last().unwrap();
    let end_x = editor
        .layout()
        .caret_rect_with(end, Affinity::Before)
        .unwrap()
        .x;
    assert_eq!(last.x, 0.0);
    assert_eq!(last.width, end_x);

    // Every middle line is fully covered.
    for span in &lines[1..lines.len() - 1] {
        let line = editor.layout().line(span.line).unwrap();
        assert_eq!((span.x, span.width), (0.0, line.width), "full line");
    }
    assert_valid(&editor);
}

#[test]
fn a_selection_boundary_belongs_to_exactly_one_line() {
    let text = "abcdefghijklmnopqrstuvwxyz";
    let mut editor = state_with(text, 80.0, 400.0);
    let boundary = editor.layout().line(0).unwrap().source.end;
    assert!(boundary > 0 && boundary < text.len(), "the line wraps");
    select(&mut editor, boundary, text.len());
    let lines = editor.selection_lines(0..editor.layout().line_count());
    assert_eq!(
        lines[0].line, 1,
        "a selection starting at a wrap boundary belongs to the later line"
    );
    assert_eq!(lines[0].x, 0.0);
    assert_eq!(lines[0].source.start, boundary);
    assert_tiles(&editor, &lines, boundary..text.len());

    // A selection ending at a boundary keeps the earlier line.
    select(&mut editor, 0, boundary);
    let lines = editor.selection_lines(0..editor.layout().line_count());
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].line, 0);
    assert_eq!(lines[0].source, 0..boundary);
}

#[test]
fn selection_lines_paint_through_hidden_markers() {
    // Wide enough for one line; the caret at the end reveals nothing here
    // because the selection head is past the markers' line-end preimage.
    let text = "**bold** text";
    let mut editor = state_with(text, 400.0, 400.0);
    select(&mut editor, 0, text.len());
    let lines = editor.selection_lines(0..editor.layout().line_count());
    assert_eq!(lines.len(), 1);
    let line = editor.layout().line(0).unwrap();
    assert_eq!(line.source, 0..text.len(), "the whole text is one line");
    assert_eq!(
        (lines[0].x, lines[0].width),
        (0.0, line.width),
        "one continuous highlight, no hole over the markers"
    );
}

#[test]
fn selection_lines_are_widget_atomic() {
    let text = "x ![image](pic.png) y";
    let widget_start = text.find("![").unwrap();
    let widget_end = widget_start + "![image](pic.png)".len();
    let char = MockMetrics::MONOSPACE_ADVANCE;
    // One unwrapped line: "x " + widget + " y".
    let mut editor = state_with(text, 400.0, 400.0);
    assert_eq!(editor.layout().line_count(), 1);
    let line_width = 4.0 * char + MockMetrics::WIDGET_ADVANCE;
    assert_eq!(editor.layout().line(0).unwrap().width, line_width);

    // A selection from the widget's left edge covers it whole (the head is at
    // the document end, so the image stays a widget).
    select(&mut editor, widget_start, text.len());
    let lines = editor.selection_lines(0..editor.layout().line_count());
    assert_eq!(lines[0].x, 2.0 * char, "starts at the widget's left edge");
    assert_eq!(
        lines[0].width,
        line_width - 2.0 * char,
        "the widget and the rest of the line are highlighted"
    );

    // Starting at the widget's right edge excludes it (after side).
    select(&mut editor, widget_end, text.len());
    let lines = editor.selection_lines(0..editor.layout().line_count());
    assert_eq!(
        lines[0].x,
        2.0 * char + MockMetrics::WIDGET_ADVANCE,
        "the highlight starts after the widget"
    );
}

#[test]
fn selection_lines_respect_the_requested_range_and_collapse() {
    let mut editor = state_with("one two three four five six", 80.0, 400.0);
    let count = editor.layout().line_count();
    assert!(count > 2);
    let end = editor.byte_len();
    select(&mut editor, 0, end);
    let all = editor.selection_lines(0..count);
    assert_eq!(all.len(), count, "every line is covered");
    let middle = editor.selection_lines(1..2);
    assert_eq!(middle.len(), 1);
    assert_eq!(middle[0].line, 1);
    let beyond = editor.selection_lines(count + 5..count + 10);
    assert!(beyond.is_empty(), "out-of-range lines are clamped away");

    select(&mut editor, 3, 3);
    assert!(
        editor.selection_lines(0..count).is_empty(),
        "a collapsed selection paints nothing"
    );
}

#[test]
fn a_fully_hidden_line_inside_the_selection_paints_a_sliver() {
    let text = "para\n\n[ref]: /url\n\nmore";
    let mut editor = state(text);
    let end = text.len();
    select(&mut editor, 0, end);
    let lines = editor.selection_lines(0..editor.layout().line_count());
    let definition =
        text.find("[ref]").unwrap()..text.find("[ref]").unwrap() + "[ref]: /url\n".len();
    let hidden = lines
        .iter()
        .find(|span| span.source == definition)
        .expect("the definition line is inside the selection");
    assert_eq!(hidden.x, 0.0);
    assert_eq!(
        hidden.width,
        editor.metrics().advance(' ').max(1.0),
        "a zero-width line still paints a sliver"
    );
}

#[test]
fn select_line_spans_multiple_blocks() {
    // F-TR-001: every block after the first has a non-zero absolute display
    // base; the hard line edges used to mix block-relative display offsets
    // into an absolute conversion and clamp to the block start.
    let mut editor = state("x\n\nabc");
    editor.select_line(4);
    assert_eq!(editor.selection().range(), 3..6, "the line after the gap");

    // A longer, multi-block document: each offset selects exactly its line.
    let text = "para\n\n[ref]: /url\n\nmore\n\nline one\nline two\nline three";
    let mut editor = state(text);
    let expected_line = |start: usize| {
        let end = text[start..]
            .find('\n')
            .map_or(text.len(), |break_at| start + break_at + 1);
        start..end
    };
    for needle in ["para", "more", "line one", "line two", "line three"] {
        let offset = text.find(needle).unwrap();
        editor.select_line(offset);
        assert_eq!(
            editor.selection().range(),
            expected_line(offset),
            "select_line at {needle:?}"
        );
    }
    // The hidden definition line selects exactly its source line, break
    // included, and nothing of the following blank line.
    let definition = text.find("[ref]").unwrap();
    editor.select_line(definition);
    assert_eq!(
        editor.selection().range(),
        expected_line(definition),
        "a hidden line does not leak into the next block"
    );
    assert_valid(&editor);
}

#[test]
fn indent_acts_on_the_caret_line_in_a_later_block() {
    // Same coordinate bug as F-TR-001: Indent/Outdent used the hard line start.
    let mut editor = state("head\n\none\ntwo");
    let offset = "head\n\none\n".len();
    editor.set_caret(Caret::before(offset));
    editor.apply(Command::Indent);
    assert_eq!(editor.text(), "head\n\none\n    two");

    let mut editor = state("head\n\none\n    two");
    editor.set_caret(Caret::before(offset + 4));
    editor.apply(Command::Outdent);
    assert_eq!(editor.text(), "head\n\none\ntwo");
}

#[test]
fn selection_ends_stay_legal_when_the_reveal_moves() {
    // F-AR-005, keyboard repro: Right into a revealed widget, Shift+Right past
    // it (the widget hides again), then an edit must act on a legal selection.
    let text = "x ![image](pic.png) y";
    let mut editor = state_with(text, 400.0, 120.0);
    for _ in 0..3 {
        editor.apply(Command::Move(Motion::Right));
    }
    assert_eq!(editor.caret().offset, 3, "inside the revealed widget");
    for _ in 0..18 {
        editor.apply(Command::Select(Motion::Right));
    }
    assert_eq!(editor.caret().offset, text.len());
    assert_eq!(
        editor.invariant_violations(),
        Vec::<String>::new(),
        "the selection ends are legal after the reveal moved"
    );
    // The anchor snapped to the widget's start: the whole widget is selected.
    assert_eq!(editor.selection().range(), 2..text.len());
    // Cut/Backspace removes the widget whole, never half its source.
    editor.apply(Command::DeleteSelection);
    assert_eq!(editor.text(), "x ");
    assert_valid(&editor);

    // The Shift+click analogue: set_selection with an anchor inside the
    // revealed widget and a head past it re-normalizes against the final
    // layout (the widget hides once the head leaves it).
    let mut editor = state_with(text, 400.0, 120.0);
    for _ in 0..3 {
        editor.apply(Command::Move(Motion::Right));
    }
    editor.set_selection(Selection::new(editor.caret(), Caret::before(text.len())));
    assert_eq!(editor.invariant_violations(), Vec::<String>::new());
    assert!(
        editor.selection().range().start == 2 || editor.selection().range().start == 19,
        "the anchor sits on a widget edge: {:?}",
        editor.selection().range()
    );
}

#[test]
fn word_selection_treats_a_widget_as_one_word() {
    let text = "x ![image](pic.png) y";
    let widget_start = text.find("![").unwrap();
    let widget_end = widget_start + "![image](pic.png)".len();
    let editor = state_with(text, 400.0, 400.0);
    for offset in [widget_start, widget_start + 5, widget_end] {
        assert_eq!(
            editor.word_range_at(offset),
            widget_start..widget_end,
            "offset {offset} is the widget"
        );
    }
    let mut editor = editor;
    editor.select_word(widget_start + 5);
    assert_eq!(editor.selection().range(), widget_start..widget_end);
}

#[test]
fn word_hits_distinguish_both_edges_of_a_widget_in_a_later_block() {
    let text = "heading\n\ntext ![photo](image.png) tail";
    let start = text.find("![").unwrap();
    let end = text.find(" tail").unwrap();
    let mut editor = state_with(text, 400.0, 400.0);
    for reveal in [false, true] {
        editor.set_reveal_syntax(reveal);
        for pos in [0, start, end] {
            editor.set_caret(Caret::before(pos));
            assert_eq!(editor.word_at_character(start), start..end);
            assert_eq!(editor.word_range_at(end), start..end);
            assert_eq!(editor.word_at_character(end), end..end + 1);
        }
    }
    editor.set_source_mode(true);
    assert_ne!(editor.word_at_character(start), start..end);
}

#[test]
fn word_range_at_stays_inside_the_document() {
    // F-AR-008: a mid-char offset used to start a run on a non-boundary and
    // overshoot the document end.
    let text = "a é中x 🙂!";
    let editor = state(text);
    for offset in 0..=text.len() + 2 {
        let range = editor.word_range_at(offset);
        assert!(
            range.start <= range.end && range.end <= text.len(),
            "offset {offset}: {range:?} inside the document"
        );
        assert!(
            text.is_char_boundary(range.start) && text.is_char_boundary(range.end),
            "offset {offset}: {range:?} on char boundaries"
        );
    }
    // The exact repro: offset 11 is inside 🙂 (9..13) and the run continues
    // into the adjacent punctuation (13..14).
    assert_eq!(editor.word_range_at(11), 9..14);
}

#[test]
fn word_commands_keep_combining_marks_and_joined_characters_with_their_bases() {
    for word in [
        "nai\u{308}ve",
        "cafe\u{301}",
        "한글",
        "👩🏽‍💻",
        "❤️",
        "中\u{FE00}文",
    ] {
        let source = format!("go {word} end");
        let mut editor = state(&source);
        for offset in 3..3 + word.len() {
            assert_eq!(
                editor.word_range_at(offset),
                3..3 + word.len(),
                "{word} byte {offset}"
            );
        }
        if word.starts_with(char::is_alphabetic) {
            editor.set_caret(Caret::before(3));
            editor.apply(Command::Move(Motion::WordRight));
            assert_eq!(editor.caret().offset, 4 + word.len(), "{word} forward");
            editor.apply(Command::Move(Motion::WordLeft));
            assert_eq!(editor.caret().offset, 3, "{word} backward");
            editor.apply(Command::DeleteWordForward);
            assert_eq!(editor.text(), "go end");
            editor.apply(Command::Undo);
            editor.set_caret(Caret::before(3 + word.len()));
            editor.apply(Command::DeleteWordBackward);
            assert_eq!(editor.text(), "go  end");
            editor.apply(Command::Undo);
            assert_eq!(editor.text(), source);
        }
    }
}

#[test]
fn copy_payload_depends_only_on_the_range() {
    // F-TR-004: the head's reveal and the selection direction must not change
    // what Copy emits.
    let text = "- one\n- two";
    let mut editor = state(text);
    let end = editor.byte_len();
    editor.set_selection(Selection::new(Caret::before(0), Caret::before(end)));
    let forward = editor.selected_text();
    editor.set_selection(Selection::new(Caret::before(end), Caret::before(0)));
    let backward = editor.selected_text();
    assert_eq!(forward, backward, "the direction never changes the payload");
    assert_eq!(forward, "one\ntwo");

    // A head inside the first line reveals its list marker; the payload still
    // comes from the stable decoration.
    editor.set_selection(Selection::new(Caret::before(0), Caret::before(5)));
    assert_eq!(editor.selected_text(), "one");
}

#[test]
fn a_line_break_only_selection_paints_no_span_past_the_line() {
    // F-AR-006: selecting just the break of "abc" painted a sliver starting
    // at the line's right edge and extending past it.
    let mut editor = state_with("abc\ndef", 400.0, 400.0);
    editor.set_selection(Selection::new(Caret::before(3), Caret::before(4)));
    let lines = editor.selection_lines(0..editor.layout().line_count());
    for span in &lines {
        let line = editor.layout().line(span.line).unwrap();
        assert!(
            span.x + span.width <= line.width + 0.01,
            "span {span:?} stays inside line width {}",
            line.width
        );
    }
}

#[test]
fn a_paste_is_its_own_undo_step() {
    // F-TR-011: a one-char paste used to extend the previous typing run.
    let mut editor = state("");
    editor.apply(Command::Insert("a".into()));
    editor.apply(Command::Insert("b".into()));
    assert_eq!(editor.history().undo_len(), 1, "typing is one run");
    editor.apply(Command::InsertPaste("c".into()));
    assert_eq!(editor.history().undo_len(), 2, "the paste is its own step");
    editor.apply(Command::Undo);
    assert_eq!(editor.text(), "ab");
    editor.apply(Command::Undo);
    assert_eq!(editor.text(), "");

    // And typing after a paste does not join it either.
    let mut editor = state("");
    editor.apply(Command::InsertPaste("c".into()));
    editor.apply(Command::Insert("d".into()));
    assert_eq!(editor.history().undo_len(), 2);
}

#[test]
fn a_range_ending_inside_a_shaped_cluster_highlights_the_cluster() {
    // "e" + combining acute is one 10 px cluster. A range ending inside it
    // (the end affinity is After) must paint the whole cluster - the caret
    // can never sit inside it - instead of collapsing to zero width.
    let editor = state_with_metrics("e\u{301}x", 400.0, 100.0, ShapedMetrics::new());
    let lines = editor.range_lines(0..1, 0..editor.layout().line_count());
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(lines[0].x, 0.0);
    assert_eq!(lines[0].width, 10.0, "the whole shaped cluster");

    // A range covering the second half of the cluster still paints it whole.
    let lines = editor.range_lines(1..3, 0..editor.layout().line_count());
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(lines[0].width, 10.0);
}
