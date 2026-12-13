//! The paint plan carries the resolved shaping style: the probe for F-AR-001,
//! where a fenced-code line was measured in Consolas but painted with the
//! proportional regular face.
//!
//! The plan's `TextRun::shape` is the exact style the layout measured the run
//! with - the block's base style (headings bold, code blocks monospace) unioned
//! with the entry's inline style - so a shaping painter never draws a run with
//! a different face than the one its caret and selection geometry came from.

mod common;

use common::app_with;
use kern_layout::ShapeStyle;
use kern_shell::{PaintPlan, Style, TextRun};

/// Every run of the plan whose text contains `needle`.
fn runs_with<'a>(plan: &'a PaintPlan, needle: &str) -> Vec<&'a TextRun> {
    plan.lines
        .iter()
        .flat_map(|line| &line.runs)
        .filter(|run| run.text.contains(needle))
        .collect()
}

#[test]
fn a_code_block_run_reports_the_monospace_style() {
    let app = app_with("```\ncode line\n```\n", 480.0, 400.0);
    let plan = app.paint_plan();
    let runs = runs_with(&plan, "code line");
    assert!(!runs.is_empty(), "the code line is painted");
    for run in runs {
        assert!(run.shape.monospace, "code block is monospace: {run:?}");
        // The inline style alone does not say so: the base style is the
        // resolved half that used to be lost.
        assert_eq!(run.style, Style::PLAIN, "{run:?}");
    }
}

#[test]
fn a_heading_run_reports_the_bold_style() {
    let app = app_with("# Heading text\n", 480.0, 400.0);
    let plan = app.paint_plan();
    let runs = runs_with(&plan, "Heading text");
    assert!(!runs.is_empty(), "the heading is painted");
    for run in runs {
        assert!(run.shape.bold, "heading is bold: {run:?}");
        assert_eq!(run.style, Style::PLAIN, "{run:?}");
    }
}

#[test]
fn inline_styles_union_with_the_block_base() {
    // A heading with inline code: bold from the block, monospace from the span.
    let app = app_with("# Head `code`\n", 480.0, 400.0);
    let plan = app.paint_plan();
    let heading = runs_with(&plan, "Head");
    assert!(!heading.is_empty());
    assert_eq!(
        heading[0].shape,
        ShapeStyle {
            bold: true,
            ..ShapeStyle::REGULAR
        }
    );
    let code = runs_with(&plan, "code");
    assert!(!code.is_empty());
    assert_eq!(
        code[0].shape,
        ShapeStyle {
            bold: true,
            monospace: true,
            ..ShapeStyle::REGULAR
        },
        "the inline code bit unions with the heading base"
    );
    // Emphasis is italic and stays inside the heading's bold.
    let app = app_with("plain *em*\n", 480.0, 400.0);
    let plan = app.paint_plan();
    let em = runs_with(&plan, "em");
    assert!(!em.is_empty());
    assert!(em[0].shape.italic, "{:?}", em[0]);
    assert!(!em[0].shape.bold, "{:?}", em[0]);
}
