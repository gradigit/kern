//! Paint plan assertions: only the viewport is painted, line positions come
//! from the layout, text runs tile each line and the caret is placed.

mod common;

use common::{app_with, numbered_lines};
use kern_shell::{LinePaint, Style};
use kern_view::Rect;

fn runs_text(line: &LinePaint) -> String {
    line.runs.iter().map(|run| run.text.as_str()).collect()
}

/// The source text of one visual line's drawable content.
fn line_source(app: &kern_shell::App<kern_view::MockMetrics>, line: usize) -> String {
    let layout = app.state().layout();
    let line = layout.line(line).expect("line exists");
    let buffer = app.state().index().text_buffer();
    let chars = buffer.byte_to_char(line.content_source.start)
        ..buffer.byte_to_char(line.content_source.end);
    buffer.slice(chars)
}

#[test]
fn plan_covers_exactly_the_viewport() {
    let app = app_with(&numbered_lines(60), 400.0, 100.0);
    let plan = app.paint_plan();
    let viewport = app.state().viewport();
    assert!(!plan.lines.is_empty());
    assert_eq!(plan.lines.len(), viewport.lines.len());
    assert_eq!(plan.lines.first().unwrap().line, viewport.lines.start);
    assert_eq!(plan.lines.last().unwrap().line, viewport.lines.end - 1);

    for (paint, index) in plan.lines.iter().zip(viewport.lines.clone()) {
        let line = app.state().layout().line(index).expect("line exists");
        assert_eq!(paint.line, index);
        assert_eq!(paint.y, line.y - viewport.top, "line {index} y");
        assert_eq!(paint.height, line.height, "line {index} height");
        assert_eq!(paint.baseline, line.baseline, "line {index} baseline");
        assert!(
            paint.y < plan.height,
            "line {index} starts below the viewport"
        );
        assert!(
            paint.y + paint.height > 0.0,
            "line {index} ends above the top"
        );
        // The runs paint the whole visible line, in order, left to right, and
        // their measured widths tile the line's width.
        let mut x = f32::NEG_INFINITY;
        let mut width = 0.0;
        for run in &paint.runs {
            assert!(run.x >= x, "line {index} runs are ordered at {:?}", run.x);
            assert!(run.width >= 0.0, "line {index} run width is non-negative");
            x = run.x;
            width += run.width;
        }
        assert!(
            (width - line.width).abs() < 0.01,
            "line {index}: run widths {width} tile the line width {}",
            line.width
        );
        assert_eq!(
            runs_text(paint),
            line_source(&app, index),
            "line {index} text"
        );
    }

    // The first, middle and last visible line are all painted with their text.
    for offset in [0, viewport.lines.len() / 2, viewport.lines.len() - 1] {
        let index = viewport.lines.start + offset;
        let paint = &plan.lines[offset];
        assert_eq!(paint.line, index);
        assert_eq!(runs_text(paint), format!("line {index}"));
    }

    // The caret is on the first line and in window coordinates.
    let caret = plan.caret().expect("caret visible");
    assert_eq!(caret, Rect::new(0.0, 0.0, 1.0, 20.0));
    assert_eq!(plan.lines[0].caret, Some(caret));
}

#[test]
fn scrolled_plan_is_shifted_and_clipped() {
    let mut app = app_with(&numbered_lines(60), 400.0, 100.0);
    let effects = app.handle(kern_shell::Event::Wheel(210.0));
    assert!(effects.contains(&kern_shell::Effect::Repaint));
    let plan = app.paint_plan();
    let viewport = app.state().viewport();
    assert_eq!(viewport.top, 210.0);
    assert_eq!(plan.lines.len(), viewport.lines.len());
    for (paint, index) in plan.lines.iter().zip(viewport.lines.clone()) {
        let line = app.state().layout().line(index).expect("line exists");
        assert_eq!(paint.y, line.y - viewport.top);
        assert!(paint.y < plan.height);
        assert!(paint.y + paint.height > 0.0);
        assert_eq!(runs_text(paint), format!("line {index}"));
    }
    assert!(
        plan.caret().is_none(),
        "the caret is off-screen after an explicit scroll"
    );
    // The first visible line is partially clipped at the top.
    assert!(plan.lines[0].y < 0.0);
    assert!(plan.lines[0].y > -plan.lines[0].height);
}

#[test]
fn markdown_runs_carry_style_and_widgets() {
    let text =
        "# Heading\n\n**bold** and `code` and [link](https://example.com)\n\n![image](pic.png)\n";
    let app = app_with(text, 800.0, 400.0);
    let plan = app.paint_plan();
    let line_with = |needle: &str| {
        plan.lines
            .iter()
            .find(|line| runs_text(line).contains(needle))
            .unwrap_or_else(|| panic!("no line contains {needle:?}"))
    };

    let bold = line_with("bold");
    assert!(
        bold.runs.iter().any(|run| run.text.contains("bold")
            && matches!(run.style, Style::Text { strong: true, .. })),
        "bold text carries the strong style: {:?}",
        bold.runs
    );
    let code = line_with("code");
    assert!(
        code.runs
            .iter()
            .any(|run| run.text.contains("code")
                && matches!(run.style, Style::Text { code: true, .. })),
        "code text carries the code style: {:?}",
        code.runs
    );
    let link = line_with("link");
    assert!(
        link.runs
            .iter()
            .any(|run| run.text.contains("link")
                && matches!(run.style, Style::Text { link: true, .. })),
        "link text carries the link style: {:?}",
        link.runs
    );

    let widget = plan
        .lines
        .iter()
        .find(|line| line.runs.iter().any(|run| run.style == Style::Widget))
        .expect("the image line paints a widget");
    assert!(
        widget.runs.iter().any(|run| run.text == "\u{FFFC}"),
        "widget run is the placeholder: {:?}",
        widget.runs
    );
}

#[test]
fn math_paints_normalized_text_with_the_math_style() {
    use kern_view::{Caret, Selection};

    // The caret starts on the last line, so the formula's line stays
    // unrevealed and renders normalized.
    let text = "before *a/b* $\\frac{a}{b}$ after\n\nsecond line\n";
    let mut app = app_with(text, 800.0, 300.0);
    app.state_mut().set_reveal_syntax(true);
    let end = app.state().byte_len();
    app.state_mut()
        .set_selection(Selection::new(Caret::before(end), Caret::before(end)));
    let plan = app.paint_plan();
    let painted: String = plan
        .lines
        .iter()
        .flat_map(|line| line.runs.iter().map(|run| run.text.as_str()))
        .collect();
    assert!(painted.contains("a/b"), "{painted:?}");
    assert!(!painted.contains("\\frac"), "raw LaTeX is never painted");
    let math = plan
        .lines
        .iter()
        .flat_map(|line| &line.runs)
        .find(|run| matches!(run.style, Style::Math { display: false }))
        .expect("an inline math run");
    assert!(math.text.contains("(a)⁄(b)"), "{math:?}");
    assert!(math.shape.italic, "math shapes italic: {:?}", math.shape);
    assert!(math.shape.math);
    assert!(plan
        .lines
        .iter()
        .flat_map(|line| &line.runs)
        .filter(|run| !matches!(run.style, Style::Math { .. }))
        .all(|run| !run.shape.math));
    app.state_mut()
        .set_selection(Selection::caret(Caret::before(text.find("frac").unwrap())));
    let source = app.paint_plan();
    assert!(source
        .lines
        .iter()
        .flat_map(|line| &line.runs)
        .all(|run| !run.shape.math));

    // Block math: the `$$` fences are hidden and the formula paints with the
    // display flag.
    let mut app = app_with("$$\n\\sqrt{x}\n$$\n\nsecond line\n", 800.0, 300.0);
    let end = app.state().byte_len();
    app.state_mut()
        .set_selection(Selection::new(Caret::before(end), Caret::before(end)));
    let plan = app.paint_plan();
    let painted: String = plan
        .lines
        .iter()
        .flat_map(|line| line.runs.iter().map(|run| run.text.as_str()))
        .collect();
    assert!(painted.contains("√(x)"), "{painted:?}");
    assert!(!painted.contains("$$"), "the fences are hidden");
    assert!(
        plan.lines
            .iter()
            .flat_map(|line| &line.runs)
            .any(|run| run.shape.math && matches!(run.style, Style::Math { display: true })),
        "the block formula carries the display math style"
    );
}

#[test]
fn math_segments_rebase_after_unicode_edits_to_an_earlier_block() {
    let mut app = app_with(
        "intro\n\ninline $\\frac{a}{b}$\n\n$$\n\\sqrt{x}\n$$",
        550.0,
        350.0,
    );
    for prefix in ["", "한글🙂 ", "longer **markdown**\n\n"] {
        app.handle(kern_shell::Event::Text(prefix.into()));
        let plan = app.paint_plan();
        let formulas: Vec<_> = plan
            .lines
            .iter()
            .flat_map(|l| &l.runs)
            .filter_map(|r| {
                if let Style::Math { display } = r.style {
                    Some((display, r.text.trim()))
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(formulas, [(false, "(a)⁄(b)"), (true, "√(x)")]);
    }
}

#[test]
fn empty_viewport_paints_nothing() {
    let app = app_with("some text", 400.0, 0.0);
    let plan = app.paint_plan();
    assert!(plan.lines.is_empty(), "zero height shows no line");
    assert!(plan.caret().is_none());
}

#[test]
fn wrapped_continuation_lines_paint_from_the_left_edge() {
    // One paragraph wrapped at a narrow width.
    let text =
        "the quick brown fox jumps over the lazy dog and keeps running far beyond the window width";
    let app = app_with(text, 120.0, 400.0);
    let plan = app.paint_plan();
    assert!(plan.lines.len() > 1, "the line wraps");
    let mut painted = String::new();
    for (offset, line) in plan.lines.iter().enumerate() {
        if offset > 0 {
            assert_eq!(
                line.runs.first().map(|run| run.x),
                Some(0.0),
                "continuation line {offset} starts at the left edge"
            );
        }
        painted.push_str(
            &line
                .runs
                .iter()
                .map(|run| run.text.as_str())
                .collect::<String>(),
        );
    }
    assert_eq!(
        painted, text,
        "every char is painted exactly once, in order"
    );
}

#[test]
fn painter_receives_the_plan() {
    use kern_shell::Painter;

    struct RecordingPainter {
        plans: Vec<kern_shell::PaintPlan>,
    }
    impl kern_shell::Painter for RecordingPainter {
        fn paint(&mut self, plan: &kern_shell::PaintPlan) {
            self.plans.push(plan.clone());
        }
    }
    let app = app_with("record me", 320.0, 120.0);
    let plan = app.paint_plan();
    let mut painter = RecordingPainter { plans: Vec::new() };
    painter.paint(&plan);
    assert_eq!(painter.plans, vec![plan], "the painter gets the frame");
}

#[test]
fn selection_spans_match_the_layout() {
    use kern_shell::{Event, MouseEvent, MouseKind, SelectionSpan};
    use kern_view::Modifiers;

    let mouse = |kind, x: f32| {
        Event::Mouse(MouseEvent {
            kind,
            x,
            y: 5.0,
            modifiers: Modifiers::NONE,
        })
    };

    // No selection: no spans, and the caret flag agrees with the caret.
    let mut app = app_with("alpha beta gamma", 400.0, 120.0);
    let plan = app.paint_plan();
    assert!(plan.lines[0].selection.is_empty());
    for line in &plan.lines {
        assert_eq!(line.caret_visible, line.caret.is_some());
    }

    // A drag from column 2 to column 6 (8 px per char).
    app.handle(mouse(MouseKind::Down, 16.0));
    app.handle(mouse(MouseKind::Drag, 48.0));
    let plan = app.paint_plan();
    assert_eq!(
        plan.lines[0].selection,
        vec![SelectionSpan {
            x: 16.0,
            width: 32.0
        }]
    );

    // A collapsed selection paints nothing again.
    app.handle(mouse(MouseKind::Down, 16.0));
    assert!(app.paint_plan().lines[0].selection.is_empty());
}

#[test]
fn selection_spans_split_across_soft_wraps() {
    use kern_shell::SelectionSpan;
    use kern_view::{Caret, Selection};

    // 8 px per char, width 80: ten chars per visual line.
    let text = "abcdefghijklmnopqrstuvwxyz0123456789";
    let mut app = app_with(text, 80.0, 400.0);
    app.state_mut()
        .set_selection(Selection::new(Caret::before(5), Caret::before(25)));
    let plan = app.paint_plan();
    assert!(plan.lines.len() >= 3);
    // Start line: from the start x to the line end.
    assert_eq!(
        plan.lines[0].selection,
        vec![SelectionSpan {
            x: 40.0,
            width: 40.0
        }]
    );
    // Middle line: full width.
    assert_eq!(
        plan.lines[1].selection,
        vec![SelectionSpan {
            x: 0.0,
            width: 80.0
        }]
    );
    // End line: from the left edge to the end x.
    assert_eq!(
        plan.lines[2].selection,
        vec![SelectionSpan {
            x: 0.0,
            width: 40.0
        }]
    );
    assert!(plan
        .lines
        .get(3)
        .is_none_or(|line| line.selection.is_empty()));

    // A selection over everything covers each visible line edge to edge.
    app.state_mut()
        .set_selection(Selection::new(Caret::before(0), Caret::before(text.len())));
    let plan = app.paint_plan();
    for line in &plan.lines {
        let layout_line = app.state().layout().line(line.line).unwrap();
        assert_eq!(
            line.selection,
            vec![SelectionSpan {
                x: 0.0,
                width: layout_line.width
            }],
            "line {}",
            line.line
        );
    }
}

#[test]
fn selection_spans_are_window_space_and_viewport_clipped() {
    use kern_shell::SelectionSpan;
    use kern_view::{Caret, Selection};

    let text = numbered_lines(60);
    let mut app = app_with(&text, 400.0, 100.0);
    let end = app.state().byte_len();
    app.state_mut()
        .set_selection(Selection::new(Caret::before(0), Caret::before(end)));
    app.handle(kern_shell::Event::Wheel(210.0));
    let plan = app.paint_plan();
    let viewport = app.state().viewport();
    assert_eq!(plan.lines.len(), viewport.lines.len());
    for line in &plan.lines {
        assert!(
            viewport.lines.contains(&line.line),
            "only viewport lines paint"
        );
        let layout_line = app.state().layout().line(line.line).unwrap();
        // Fully selected lines: the span is the whole line, in line coordinates
        // (line x is 0 in M0, and the plan does not shift x by scrolling).
        assert_eq!(
            line.selection,
            vec![SelectionSpan {
                x: 0.0,
                width: layout_line.width
            }]
        );
    }
}

#[test]
fn a_line_break_selection_paints_nothing_past_the_line() {
    // F-AR-006: selecting just the break of "abc" must not paint an 8 px
    // rectangle starting at the line's right edge.
    use kern_view::{Caret, Selection};

    let mut app = app_with("abc\ndef", 400.0, 400.0);
    app.state_mut()
        .set_selection(Selection::new(Caret::before(3), Caret::before(4)));
    let plan = app.paint_plan();
    for line in &plan.lines {
        let layout_line = app.state().layout().line(line.line).unwrap();
        for span in &line.selection {
            assert!(
                span.x + span.width <= layout_line.width + 0.01,
                "span {span:?} stays inside line width {}",
                layout_line.width
            );
        }
    }
}

/// A valid Mermaid fence is one atomic diagram widget: the plan carries the
/// node boxes, edge polylines and labels, and the reserved line height is the
/// diagram's.
#[test]
fn mermaid_paints_as_one_diagram_widget() {
    let text = "before\n\n```mermaid\nflowchart LR\n  A[Open] -->|yes| B{Decide?}\n  B --> C(Done)\n```\n\nafter\n";
    let app = app_with(text, 800.0, 500.0);
    let plan = app.paint_plan();
    let diagram_line = plan
        .lines
        .iter()
        .find(|line| !line.diagrams.is_empty())
        .expect("the mermaid block paints a diagram");
    let diagram = &diagram_line.diagrams[0];
    // The widget owns its line: no text run stands in for it.
    assert!(diagram_line.runs.is_empty(), "{:?}", diagram_line.runs);
    assert!(
        diagram.rect.height > 20.0,
        "a diagram is taller than one line"
    );
    assert_eq!(diagram.rect.height, diagram_line.height);
    // Nodes, edges and labels are all in the plan.
    assert_eq!(diagram.nodes.len(), 3, "{:?}", diagram.nodes);
    assert_eq!(diagram.edges.len(), 2, "{:?}", diagram.edges);
    for edge in &diagram.edges {
        assert!(edge.points.len() >= 2);
        assert!(edge.arrow);
    }
    let labels: Vec<&str> = diagram
        .labels
        .iter()
        .map(|label| label.text.as_str())
        .collect();
    assert!(labels.contains(&"Open"), "{labels:?}");
    assert!(labels.contains(&"Decide?"), "{labels:?}");
    assert!(labels.contains(&"Done"), "{labels:?}");
    assert!(labels.contains(&"yes"), "{labels:?}");
    // Node labels paint with the node role, the edge label with the edge one.
    assert!(diagram
        .labels
        .iter()
        .any(|label| label.text == "Open" && !label.edge));
    assert!(diagram
        .labels
        .iter()
        .any(|label| label.text == "yes" && label.edge));
    // Every box and point stays inside the widget cell.
    for node in &diagram.nodes {
        assert!(node.rect.x >= diagram.rect.x - 0.01);
        assert!(node.rect.y >= diagram.rect.y - 0.01);
        assert!(node.rect.x + node.rect.width <= diagram.rect.x + diagram.rect.width + 0.01);
        assert!(node.rect.y + node.rect.height <= diagram.rect.y + diagram.rect.height + 0.01);
    }
}

#[test]
fn mermaid_long_labels_are_clipped_to_their_own_space() {
    use kern_view::{MockMetrics, TextMetrics};
    let line_height = MockMetrics::monospace().line_height();
    for direction in ["TD", "BT", "LR", "RL"] {
        let text = format!(
            "before\n\n```mermaid\nflowchart {direction}\n A -->|{}| B\n A -->|ok| C\n```\n",
            "large ".repeat(28)
        );
        let plan = app_with(&text, 800.0, 500.0).paint_plan();
        let diagram = plan
            .lines
            .iter()
            .flat_map(|line| &line.diagrams)
            .next()
            .unwrap();
        let labels: Vec<_> = diagram.labels.iter().filter(|label| label.edge).collect();
        assert_eq!(labels.len(), 2, "{direction}");
        assert!(labels[0].text.ends_with('…'));
        assert_eq!(labels[1].text, "ok");
        for label in &diagram.labels {
            let bounds = Rect::new(label.x, label.y, label.width, line_height);
            assert!(bounds.x >= diagram.rect.x && bounds.right() <= diagram.rect.right());
            assert!(bounds.y >= diagram.rect.y && bounds.bottom() <= diagram.rect.bottom());
            if label.edge {
                for node in &diagram.nodes {
                    let rect = node.rect;
                    assert!(
                        bounds.right() <= rect.x
                            || bounds.x >= rect.right()
                            || bounds.bottom() <= rect.y
                            || bounds.y >= rect.bottom(),
                        "{direction} {label:?} intersects {rect:?}"
                    );
                }
            }
        }
    }
}

/// An invalid or unsupported Mermaid block paints exactly like the code block
/// it was: no diagram, the source text as runs.
#[test]
fn mermaid_fallback_paints_the_code_block_exactly() {
    use kern_view::{Caret, Selection};

    let invalid = "```mermaid\nflowchart TD\n  subgraph one\n  A --> B\n```\n\nafter\n";
    let plain = "```plainxx\nflowchart TD\n  subgraph one\n  A --> B\n```\n\nafter\n";
    // The caret is outside the block, so the fence lines are hidden in both
    // documents and the info word cannot show up in the painted runs.
    let mut rendered_app = app_with(invalid, 800.0, 400.0);
    let end = rendered_app.state().byte_len();
    rendered_app
        .state_mut()
        .set_selection(Selection::new(Caret::before(end), Caret::before(end)));
    let mut code_app = app_with(plain, 800.0, 400.0);
    code_app
        .state_mut()
        .set_selection(Selection::new(Caret::before(end), Caret::before(end)));
    let rendered = rendered_app.paint_plan();
    let code = code_app.paint_plan();
    assert_eq!(rendered.lines.len(), code.lines.len());
    for (rendered, code) in rendered.lines.iter().zip(&code.lines) {
        assert!(rendered.diagrams.is_empty());
        assert_eq!(rendered.runs, code.runs, "same bytes, same runs");
        assert_eq!(rendered.height, code.height, "same reserved height");
    }
}

/// The caret's line reveals the Mermaid source: no diagram, the fence text
/// painted instead.
#[test]
fn mermaid_source_reveals_on_the_caret_line() {
    use kern_view::{Caret, Selection};

    let text = "```mermaid\nflowchart TD\n  A --> B\n```\n\nafter\n";
    let mut app = app_with(text, 800.0, 400.0);
    app.state_mut().set_reveal_syntax(true);
    let inside = text.find("A --> B").expect("edge text");
    app.state_mut()
        .set_selection(Selection::new(Caret::before(inside), Caret::before(inside)));
    let plan = app.paint_plan();
    assert!(plan.lines.iter().all(|line| line.diagrams.is_empty()));
    let painted: String = plan
        .lines
        .iter()
        .flat_map(|line| line.runs.iter().map(|run| run.text.as_str()))
        .collect();
    assert!(painted.contains("flowchart TD"), "{painted:?}");
    assert!(painted.contains("A --> B"), "{painted:?}");
}
