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
