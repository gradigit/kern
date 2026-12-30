//! Editing M1 policies: mouse selection, clipboard, focus and scrollbar.
//!
//! The host is absent on purpose: every Win32 message is represented by the
//! [`Event`] the host would translate it into, so the policy is asserted on
//! any platform.

mod common;

use common::{app_with, numbered_lines, repaints, type_text};
use kern_shell::{
    shell_shortcut, Effect, Event, MouseEvent, MouseKind, ScrollBarEvent, ScrollMetrics,
    ShellAction,
};
use kern_view::{Key, KeyEvent, MockMetrics, Modifiers, TextMetrics};

/// One mouse event with no modifier held.
fn mouse(kind: MouseKind, x: f32, y: f32) -> Event {
    Event::Mouse(MouseEvent {
        kind,
        x,
        y,
        modifiers: Modifiers::NONE,
    })
}

/// One mouse event with Shift held.
fn shift_mouse(kind: MouseKind, x: f32, y: f32) -> Event {
    Event::Mouse(MouseEvent {
        kind,
        x,
        y,
        modifiers: Modifiers::SHIFT,
    })
}

/// x of character column `column` in monospace metrics.
fn column(column: usize) -> f32 {
    column as f32 * MockMetrics::MONOSPACE_ADVANCE
}

fn ctrl(key: Key) -> KeyEvent {
    KeyEvent::new(key).with(Modifiers::CTRL)
}

#[test]
fn click_places_the_caret_drag_extends_and_shift_click_keeps_the_anchor() {
    let mut app = app_with("alpha beta gamma", 400.0, 120.0);

    // A click positions the caret and collapses the selection.
    app.handle(mouse(MouseKind::Down, column(3), 5.0));
    assert_eq!(app.state().caret().offset, 3);
    assert!(app.state().selection().is_collapsed());
    app.handle(mouse(MouseKind::Up, column(3), 5.0));

    // A drag extends from the press and keeps its anchor when reversed.
    app.handle(mouse(MouseKind::Down, column(2), 5.0));
    app.handle(mouse(MouseKind::Drag, column(8), 5.0));
    assert_eq!(app.state().selection().range(), 2..8);
    assert_eq!(app.state().caret().offset, 8);
    app.handle(mouse(MouseKind::Drag, column(4), 5.0));
    assert_eq!(app.state().selection().range(), 2..4, "the anchor stays");
    app.handle(mouse(MouseKind::Drag, column(1), 5.0));
    assert_eq!(
        app.state().selection().range(),
        1..2,
        "dragging past the anchor selects backwards"
    );
    app.handle(mouse(MouseKind::Up, column(1), 5.0));

    // After the release a move without a press is ignored.
    app.handle(mouse(MouseKind::Drag, column(9), 5.0));
    assert_eq!(app.state().selection().range(), 1..2);

    // Shift-click extends from the selection anchor (the drag's start).
    app.handle(shift_mouse(MouseKind::Down, column(10), 5.0));
    assert_eq!(app.state().selection().range(), 2..10);
    assert_eq!(app.state().selection().anchor.offset, 2);
    app.handle(shift_mouse(MouseKind::Down, column(3), 5.0));
    assert_eq!(app.state().selection().range(), 2..3);

    // A plain click clears the selection again.
    app.handle(mouse(MouseKind::Down, column(5), 5.0));
    assert!(app.state().selection().is_collapsed());
    assert_eq!(app.state().caret().offset, 5);
}

#[test]
fn double_click_selects_a_word_and_triple_click_a_line() {
    let mut app = app_with("alpha beta", 400.0, 120.0);
    app.handle(mouse(MouseKind::DoubleClick, column(7), 5.0));
    assert_eq!(app.state().selection().range(), 6..10, "beta");

    let mut app = app_with("one\ntwo\nthree", 400.0, 120.0);
    app.handle(mouse(MouseKind::TripleClick, column(0), 25.0));
    assert_eq!(
        app.state().selection().range(),
        4..8,
        "line two and its break"
    );
    // The short third line selects to the document end.
    app.handle(mouse(MouseKind::TripleClick, column(0), 45.0));
    assert_eq!(app.state().selection().range(), 8..13);
}

#[test]
fn a_click_below_the_last_line_clamps_to_the_document() {
    let mut app = app_with("abc", 400.0, 120.0);
    // Inside the editor viewport but below the only line: hit testing clamps.
    let editor_bottom = app.state().viewport_height() - 1.0;
    app.handle(mouse(MouseKind::Down, 10_000.0, editor_bottom));
    assert_eq!(
        app.state().caret().offset,
        3,
        "clamped to the last line end"
    );
    app.handle(mouse(MouseKind::Down, -10.0, -10.0));
    assert_eq!(
        app.state().caret().offset,
        0,
        "clamped to the first line start"
    );
    // The status row is chrome: a click there changes nothing.
    let status_y = app.paint_plan().status.expect("status line").rect.y + 2.0;
    let caret = app.state().caret();
    let effects = app.handle(mouse(MouseKind::Down, 10.0, status_y));
    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(app.state().caret(), caret);
}

#[test]
fn dragging_past_the_viewport_scrolls() {
    let text = numbered_lines(80);
    let mut app = app_with(&text, 400.0, 100.0);
    assert_eq!(app.state().scroll(), 0.0);
    app.handle(mouse(MouseKind::Down, 0.0, 5.0));
    app.handle(mouse(MouseKind::Drag, 0.0, 150.0));
    assert!(app.state().scroll() > 0.0, "the drag scrolled the view");
    assert!(
        app.state().selection().range().end > 10,
        "the selection reached beyond the viewport: {:?}",
        app.state().selection().range()
    );
}

#[test]
fn copy_and_cut_emit_the_selected_text() {
    let mut app = app_with("alpha beta\ngamma", 400.0, 120.0);
    app.handle(Event::Key(ctrl(Key::Char('a'))));
    let effects = app.handle(Event::Copy);
    assert_eq!(
        effects,
        vec![Effect::SetClipboard("alpha beta\ngamma".into())],
        "multi-line copy is the display text"
    );
    assert_eq!(app.text(), "alpha beta\ngamma", "copy edits nothing");

    // Unicode goes through unchanged.
    let mut app = app_with("é中🙂 x", 400.0, 120.0);
    app.handle(Event::Key(ctrl(Key::Char('a'))));
    assert_eq!(
        app.handle(Event::Copy),
        vec![Effect::SetClipboard("é中🙂 x".into())]
    );

    // Cut copies and deletes in one step.
    let mut app = app_with("alpha beta", 400.0, 120.0);
    app.handle(Event::Key(ctrl(Key::Char('a'))));
    let effects = app.handle(Event::Cut);
    let [Effect::CutToClipboard { text, target }] = effects.as_slice() else {
        panic!("cut requests a clipboard transfer: {effects:?}");
    };
    assert_eq!(text, "alpha beta");
    assert_eq!(app.text(), "alpha beta", "no deletion before success");
    let effects = app.handle(Event::CutCopied(*target));
    assert!(repaints(&effects));
    assert_eq!(app.text(), "");
    app.handle(Event::Key(ctrl(Key::Char('z'))));
    assert_eq!(app.text(), "alpha beta", "cut is one undo step");
}

#[test]
fn failed_or_reentrant_clipboard_operations_never_delete_other_text() {
    for change in ["selection", "revision", "document", "find"] {
        let mut app = app_with("alpha", 400.0, 120.0);
        app.handle(Event::Key(ctrl(Key::Char('a'))));
        let effects = app.handle(Event::Key(ctrl(Key::Char('x'))));
        let [Effect::CutToClipboard { target, .. }] = effects.as_slice() else {
            panic!("missing clipboard request");
        };
        // The host reports no success when the clipboard is busy.
        assert_eq!(app.text(), "alpha");
        assert_eq!(app.state().selection().range(), 0..5);
        assert!(!app.is_dirty());
        match change {
            "selection" => {
                app.handle(Event::Key(KeyEvent::new(Key::Left)));
            }
            "revision" => {
                app.handle(Event::Text("bravo".into()));
                app.handle(Event::Key(ctrl(Key::Char('a'))));
            }
            "document" => {
                app.open_text(common::scratch("other.md"), "bravo");
                app.handle(Event::Key(ctrl(Key::Char('a'))));
            }
            _ => {
                app.handle(Event::FindOpen);
                assert!(app.handle(Event::Cut).is_empty());
            }
        }
        let before = app.text();
        app.handle(Event::CutCopied(*target));
        assert_eq!(app.text(), before, "{change} changed while copying");
    }
}

#[test]
fn paste_inserts_the_provided_text_and_normalizes_newlines() {
    let mut app = app_with("ac", 400.0, 120.0);
    app.handle(Event::Key(KeyEvent::new(Key::Right)));
    let effects = app.handle(Event::Clipboard(Some("b\r\nc\r".into())));
    assert!(repaints(&effects));
    assert_eq!(app.text(), "ab\nc\nc", "CRLF and lone CR become LF");

    // Paste replaces the selection.
    let mut app = app_with("alpha", 400.0, 120.0);
    app.handle(mouse(MouseKind::Down, column(0), 5.0));
    app.handle(mouse(MouseKind::Drag, column(2), 5.0));
    app.handle(Event::Clipboard(Some("ZZ".into())));
    assert_eq!(app.text(), "ZZpha");
}

#[test]
fn clipboard_edge_cases_are_no_ops() {
    let mut app = app_with("abc", 400.0, 120.0);
    assert!(app.handle(Event::Copy).is_empty(), "empty selection");
    assert!(app.handle(Event::Cut).is_empty(), "empty selection");
    assert_eq!(
        app.handle(Event::Paste),
        vec![Effect::RequestClipboard],
        "paste asks the host for the clipboard"
    );
    assert!(app.handle(Event::Clipboard(None)).is_empty());
    assert_eq!(app.text(), "abc");

    // Ctrl shortcuts are shell actions, decided in one place.
    assert_eq!(
        shell_shortcut(ctrl(Key::Char('c'))),
        Some(ShellAction::Copy)
    );
    assert_eq!(shell_shortcut(ctrl(Key::Char('x'))), Some(ShellAction::Cut));
    assert_eq!(
        shell_shortcut(ctrl(Key::Char('v'))),
        Some(ShellAction::Paste)
    );
    assert_eq!(
        shell_shortcut(KeyEvent::new(Key::Char('c'))),
        None,
        "plain letters belong to the view"
    );
}

#[test]
fn focus_controls_the_caret_and_seals_the_undo_run() {
    let mut app = app_with("hello", 400.0, 120.0);
    assert!(app.is_focused(), "the app starts focused");
    assert!(app.paint_plan().caret().is_some());

    let effects = app.handle(Event::Focus(false));
    assert!(repaints(&effects));
    assert!(!app.is_focused());
    let plan = app.paint_plan();
    assert!(
        plan.caret().is_none(),
        "an unfocused window paints no caret"
    );
    assert!(plan
        .lines
        .iter()
        .all(|line| !line.caret_visible && line.caret.is_none()));

    app.handle(Event::Focus(true));
    assert!(app.is_focused());
    assert!(app.paint_plan().caret().is_some());

    // Losing focus seals the open typing run: the next edit is a new step.
    let mut app = app_with("", 400.0, 120.0);
    type_text(&mut app, "ab");
    app.handle(Event::Focus(false));
    type_text(&mut app, "c");
    app.handle(Event::Key(ctrl(Key::Char('z'))));
    assert_eq!(app.text(), "ab");
    app.handle(Event::Key(ctrl(Key::Char('z'))));
    assert_eq!(app.text(), "");
}

#[test]
fn scrollbar_events_scroll_and_clamp() {
    let text = numbered_lines(40);
    let mut app = app_with(&text, 400.0, 100.0);
    let line = app.state().metrics().line_height();
    let max = app.document_height() - app.state().viewport_height();

    app.handle(Event::ScrollBar(ScrollBarEvent::LineDown));
    assert_eq!(app.state().scroll(), line);
    app.handle(Event::ScrollBar(ScrollBarEvent::LineUp));
    assert_eq!(app.state().scroll(), 0.0);

    let page = app.state().viewport_height() - line;
    app.handle(Event::ScrollBar(ScrollBarEvent::PageDown));
    assert_eq!(app.state().scroll(), page);
    app.handle(Event::ScrollBar(ScrollBarEvent::PageUp));
    assert_eq!(app.state().scroll(), 0.0);

    app.handle(Event::ScrollBar(ScrollBarEvent::Thumb(350.0)));
    assert_eq!(app.state().scroll(), 350.0);
    app.handle(Event::ScrollBar(ScrollBarEvent::Bottom));
    assert_eq!(app.state().scroll(), max);
    app.handle(Event::ScrollBar(ScrollBarEvent::Top));
    assert_eq!(app.state().scroll(), 0.0);

    // Out-of-range requests clamp at both ends.
    app.handle(Event::ScrollBar(ScrollBarEvent::Thumb(1e9)));
    assert_eq!(app.state().scroll(), max);
    app.handle(Event::ScrollBar(ScrollBarEvent::Thumb(-100.0)));
    assert_eq!(app.state().scroll(), 0.0);
}

/// The last `SetScrollInfo` effect of a batch, if any.
fn scroll_info(effects: &[Effect]) -> Option<ScrollMetrics> {
    effects.iter().rev().find_map(|effect| match effect {
        Effect::SetScrollInfo(metrics) => Some(*metrics),
        _ => None,
    })
}

#[test]
fn scrollbar_metrics_follow_document_viewport_and_scroll() {
    let mut app = app_with(&numbered_lines(40), 400.0, 100.0);

    let effects = app.handle(Event::ScrollBar(ScrollBarEvent::LineDown));
    let metrics = scroll_info(&effects).expect("scrolling reports the thumb move");
    assert_eq!(metrics.position, 20.0);
    assert_eq!(metrics.max, app.document_height());
    assert_eq!(metrics.page, 100.0 - app.status_height());
    assert_eq!(metrics, app.scroll_metrics());

    // A resize changes the page (and re-clamps the scroll).
    let effects = app.handle(Event::Resize {
        width: 400.0,
        height: 60.0,
    });
    let metrics = scroll_info(&effects).expect("a resize reports the new page");
    assert_eq!(metrics.page, 60.0 - app.status_height());
    assert_eq!(metrics.max, app.document_height());

    // An edit that grows the document changes the range.
    let before = app.document_height();
    app.handle(Event::Key(ctrl(Key::Home)));
    let effects = type_text(&mut app, "a new line\n");
    assert!(app.document_height() > before, "the document grew");
    let metrics = scroll_info(&effects).expect("the range follows the document");
    assert_eq!(metrics.max, app.document_height());
    assert_eq!(metrics.page, app.state().viewport_height());

    // A zero wheel moves nothing: no scrollbar effect.
    let effects = app.handle(Event::Wheel(0.0));
    assert!(scroll_info(&effects).is_none());

    // Nothing changed: no effect at all.
    let effects = app.handle(mouse(MouseKind::Up, 0.0, 0.0));
    assert!(effects.is_empty(), "{effects:?}");
}

#[test]
fn a_click_at_a_wrap_boundary_paints_on_the_clicked_line() {
    // F-TR-002: 8 px per char, width 80: ten chars per visual line.
    let text = "abcdefghijklmnopqrstuvwxyz";
    let mut app = app_with(text, 80.0, 400.0);
    let second = app.state().layout().line(1).unwrap();

    // The left half of the first char of a continuation line belongs to it.
    app.handle(mouse(MouseKind::Down, 0.0, second.y + 5.0));
    assert_eq!(app.state().caret().offset, second.source.start);
    assert_eq!(app.state().caret().affinity, kern_view::Affinity::After);
    let rect = app.state().caret_rect().unwrap();
    assert!(
        rect.y >= second.y - 0.01 && rect.y < second.y + second.height,
        "caret {rect:?} paints on line 1 ({second:?})"
    );

    // The right half of the last char of a line stays on that line.
    let first = app.state().layout().line(0).unwrap();
    app.handle(mouse(MouseKind::Down, first.width, first.y + 5.0));
    assert_eq!(app.state().caret().offset, first.source.end);
    let rect = app.state().caret_rect().unwrap();
    assert!(
        rect.y >= first.y - 0.01 && rect.y < first.y + first.height,
        "caret {rect:?} paints on line 0 ({first:?})"
    );
}

#[test]
fn double_click_on_an_image_selects_the_widget() {
    // F-AR-009/F-TR-012: the widget is one atomic word, not the adjacent `)`.
    let text = "x ![image](pic.png) y";
    let widget_start = text.find("![").unwrap();
    let widget_end = widget_start + "![image](pic.png)".len();
    for x in [16.0 + 4.0, 16.0 + 20.0] {
        let mut app = app_with(text, 400.0, 400.0);
        app.handle(mouse(MouseKind::DoubleClick, x, 5.0));
        assert_eq!(
            app.state().selection().range(),
            widget_start..widget_end,
            "double click at x={x}"
        );
    }
}

#[test]
fn a_double_click_drag_or_shift_click_extends_by_whole_words_in_either_direction() {
    let mut app = app_with("alpha beta gamma delta", 400.0, 120.0);
    app.handle(mouse(MouseKind::DoubleClick, column(7), 5.0));
    assert_eq!(app.state().selected_source(), "beta");
    for (position, expected, head) in [
        (8, "beta", 10),
        (12, "beta gamma", 16),
        (2, "alpha beta", 0),
        (20, "beta gamma delta", 22),
        (7, "beta", 10),
    ] {
        app.handle(mouse(MouseKind::Drag, column(position), 5.0));
        assert_eq!(
            app.state().selected_source(),
            expected,
            "drag to {position}"
        );
        assert_eq!(app.state().caret().offset, head);
    }
    app.handle(mouse(MouseKind::Up, column(7), 5.0));
    for (position, expected) in [(1, "alpha beta"), (12, "beta gamma")] {
        app.handle(shift_mouse(MouseKind::Down, column(position), 5.0));
        app.handle(mouse(MouseKind::Up, column(position), 5.0));
        assert_eq!(app.state().selected_source(), expected);
    }
    app.handle(mouse(MouseKind::Down, column(3), 5.0));
    app.handle(shift_mouse(MouseKind::Down, column(11), 5.0));
    assert_eq!(app.state().selection().range(), 3..11);
}

#[test]
fn double_click_uses_the_painted_character_including_its_trailing_half() {
    let mut app = app_with("alpha beta  gamma", 400., 120.);
    for (x, expected) in [(4.9, "alpha"), (5.9, " "), (9.9, "beta"), (11.8, "  ")] {
        app.handle(mouse(
            MouseKind::DoubleClick,
            x * MockMetrics::MONOSPACE_ADVANCE,
            5.0,
        ));
        assert_eq!(app.state().selected_source(), expected, "x = {x}");
    }
}

#[test]
fn triple_click_drag_keeps_whole_hard_lines_across_wraps_and_reversals() {
    let text = "one\nsecond line is long\nthree\nfour";
    let mut app = app_with(text, column(9), 400.0);
    let y = |offset| {
        let layout = app.state().layout();
        let line = layout.line(layout.line_at_source(offset).unwrap()).unwrap();
        line.y + line.height * 0.5
    };
    let (first, second, third, fourth) = (y(1), y(19), y(25), y(31));
    app.handle(mouse(MouseKind::TripleClick, column(3), second));
    assert_eq!(app.state().selected_source(), "second line is long\n");
    app.handle(mouse(MouseKind::Drag, column(1), third));
    assert_eq!(
        app.state().selected_source(),
        "second line is long\nthree\n"
    );
    app.handle(mouse(MouseKind::Drag, column(1), first));
    assert_eq!(app.state().selected_source(), "one\nsecond line is long\n");
    app.handle(mouse(MouseKind::Up, column(1), first));
    app.handle(shift_mouse(MouseKind::Down, column(2), fourth));
    assert_eq!(
        app.state().selected_source(),
        "second line is long\nthree\nfour"
    );
}

#[test]
fn a_new_edit_resets_word_extension_even_after_undo() {
    let mut app = app_with("alpha beta gamma", 400., 120.);
    app.handle(mouse(MouseKind::DoubleClick, column(7), 5.0));
    app.handle(mouse(MouseKind::Up, column(7), 5.0));
    type_text(&mut app, "test");
    app.handle(Event::Key(ctrl(Key::Char('z'))));
    assert_eq!(app.state().selected_source(), "beta");
    app.handle(shift_mouse(MouseKind::Down, column(13), 5.0));
    assert_eq!(app.state().selection().range(), 6..13);
}

#[test]
fn copy_of_a_fully_hidden_selection_keeps_the_clipboard() {
    // F-AR-007: a selection over hidden source has an empty payload; copying
    // it must not emit SetClipboard("").
    let mut app = app_with("para\n\n[ref]: /url\n\nmore", 400.0, 400.0);
    app.handle(mouse(MouseKind::TripleClick, 0.0, 25.0));
    assert!(!app.state().selection().is_collapsed());
    let effects = app.handle(Event::Copy);
    assert!(effects.is_empty(), "no clipboard wipe: {effects:?}");

    // Cut still deletes the explicit selection but claims no copy.
    let effects = app.handle(Event::Cut);
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::SetClipboard(_))),
        "cut of hidden source sets no clipboard: {effects:?}"
    );
    assert_eq!(app.text(), "para\n\n\nmore");
}

#[test]
fn opening_a_document_drops_a_pending_drag() {
    // F-AR-012: the press anchor of the old document must not extend into the
    // new one.
    let mut app = app_with("aaaaaaaaaa", 400.0, 120.0);
    app.handle(mouse(MouseKind::Down, 40.0, 5.0));
    let path = common::scratch("drag-anchor-open.md");
    app.open_text(path, "b");
    app.handle(mouse(MouseKind::Drag, 0.0, 5.0));
    assert!(
        app.state().selection().is_collapsed(),
        "a drag with no press in the new document is ignored: {:?}",
        app.state().selection()
    );
}

#[test]
fn scrollbar_on_a_short_document_does_nothing() {
    let mut app = app_with("abc", 400.0, 200.0);
    for request in [
        ScrollBarEvent::LineDown,
        ScrollBarEvent::PageDown,
        ScrollBarEvent::Thumb(100.0),
        ScrollBarEvent::Bottom,
    ] {
        let effects = app.handle(Event::ScrollBar(request));
        assert!(effects.is_empty(), "{request:?}: {effects:?}");
        assert_eq!(app.state().scroll(), 0.0, "{request:?} cannot scroll");
    }
}

#[test]
fn multi_block_copy_payload_is_the_visible_text() {
    let mut app = app_with("para\n\n[ref]: /url\n\n**more**\n", 400.0, 400.0);
    app.handle(Event::Key(ctrl(Key::Char('a'))));
    assert_eq!(
        app.handle(Event::Copy),
        vec![Effect::SetClipboard("para\nmore\n".into())],
        "hidden definitions contribute nothing, styles do not change the text"
    );
}

#[test]
fn a_paste_is_not_grouped_with_typing() {
    let mut app = app_with("", 400.0, 120.0);
    type_text(&mut app, "a");
    type_text(&mut app, "b");
    app.handle(Event::Clipboard(Some("c".into())));
    key_with_undo(&mut app);
    assert_eq!(app.text(), "ab", "the paste undoes alone");
    key_with_undo(&mut app);
    assert_eq!(app.text(), "");
}

fn key_with_undo(app: &mut kern_shell::App<MockMetrics>) {
    app.handle(Event::Key(ctrl(Key::Char('z'))));
}

#[test]
fn formatting_shortcuts_compose_with_copy_and_undo() {
    for (key, modifiers, marker) in [
        ('b', Modifiers::CTRL, "**"),
        ('i', Modifiers::CTRL, "*"),
        ('e', Modifiers::CTRL, "`"),
        ('x', Modifiers::CTRL_SHIFT, "~~"),
    ] {
        let mut app = app_with("한글", 400.0, 120.0);
        app.handle(Event::Key(ctrl(Key::Char('a'))));
        let effects = app.handle(Event::Key(KeyEvent::new(Key::Char(key)).with(modifiers)));
        assert!(repaints(&effects));
        assert!(!effects.iter().any(|e| matches!(e, Effect::SetClipboard(_))));
        assert_eq!(app.text(), format!("{marker}한글{marker}"));
        app.handle(Event::Key(ctrl(Key::Char('a'))));
        let effects = app.handle(Event::Key(
            KeyEvent::new(Key::Char('c')).with(Modifiers::CTRL_SHIFT),
        ));
        assert!(effects.contains(&Effect::SetClipboard(app.text())));
        app.handle(Event::Key(ctrl(Key::Char('z'))));
        assert_eq!(app.text(), "한글");
        assert!(!app.is_dirty());
    }
}

#[test]
fn shift_enter_inserts_one_newline_as_a_separate_undo_step() {
    let mut app = app_with("", 400.0, 120.0);
    type_text(&mut app, "one");
    app.handle(Event::Key(KeyEvent::new(Key::Enter).with(Modifiers::SHIFT)));
    assert_eq!(app.text(), "one\n");
    app.handle(Event::Key(ctrl(Key::Char('z'))));
    assert_eq!(app.text(), "one");
}

#[test]
fn context_press_keeps_selected_text_and_never_activates_the_link() {
    let mut app = app_with("alpha beta gamma", 400.0, 200.0);
    app.handle(mouse(MouseKind::DoubleClick, column(7), 5.0));
    let before = app.state().selection();
    assert_eq!(app.state().selected_source(), "beta");
    app.handle(mouse(MouseKind::Context, column(9), 5.0));
    assert_eq!(app.state().selection(), before);
    app.handle(mouse(MouseKind::Context, column(2), 5.0));
    assert!(app.state().selection().is_collapsed());
    assert_eq!(app.state().caret().offset, 2);

    let mut app = app_with("A [link](https://example.org)", 400.0, 200.0);
    let effects = app.handle(Event::Mouse(MouseEvent {
        kind: MouseKind::Context,
        x: column(3),
        y: 5.0,
        modifiers: Modifiers::CTRL,
    }));
    assert!(!effects
        .iter()
        .any(|effect| matches!(effect, Effect::OpenUrl(_))));
    assert!(!app.is_dirty());
}
