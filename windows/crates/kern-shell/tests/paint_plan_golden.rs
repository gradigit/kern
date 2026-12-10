//! Paint-plan golden: the recording painter's frame for a fixture document,
//! compared exactly against a checked-in rendering.
//!
//! The golden is a deterministic text rendering of [`PaintPlan`] (one line per
//! plan field, text run, hit span, selection span and composition run). It is
//! regenerated only on purpose:
//!
//! ```text
//! cd windows && KERN_REGENERATE_GOLDEN=1 cargo test -p kern-shell \
//!     --test paint_plan_golden -- --ignored regenerate_paint_plan_golden
//! ```
//!
//! Regeneration is a reviewed diff: a change here means the plan (wrapping,
//! styling, caret or strip geometry) changed.

mod common;

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use common::{app_with, key_with};
use kern_shell::{App, Event, LinePaint, PaintPlan, Style};
use kern_view::{Caret, Key, MockMetrics, Modifiers, Selection};

/// Fixture document the plan is recorded for.
const FIXTURE: &str = "test-fixtures/readme-showcase.md";
/// Golden file, relative to this crate.
const GOLDEN: &str = "tests/golden/paint_plan.golden";

fn fixture_path() -> PathBuf {
    let start = Path::new(env!("CARGO_MANIFEST_DIR"));
    start
        .ancestors()
        .find(|dir| dir.join(FIXTURE).is_file())
        .map(|root| root.join(FIXTURE))
        .unwrap_or_else(|| panic!("fixture {FIXTURE} not found above {}", start.display()))
}

/// The fixture with LF line endings: a Windows checkout with `autocrlf`
/// materializes CRLF, which would change the plan and the golden.
fn fixture_text() -> String {
    std::fs::read_to_string(fixture_path())
        .expect("read fixture")
        .replace("\r\n", "\n")
}

fn golden_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(GOLDEN)
}

/// A JSON-style quoted string: deterministic and unambiguous for any text.
fn quote(text: &str) -> String {
    let mut out = String::from("\"");
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if (ch as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", ch as u32);
            }
            ch => out.push(ch),
        }
    }
    out.push('"');
    out
}

/// Stable name of a run style.
fn style_name(style: Style) -> String {
    match style {
        Style::Widget => "widget".to_string(),
        Style::Composition => "composition".to_string(),
        Style::Text {
            emphasis,
            strong,
            strikethrough,
            code,
            link,
            marker,
        } => {
            let mut bits = Vec::new();
            for (on, name) in [
                (emphasis, "em"),
                (strong, "strong"),
                (strikethrough, "strike"),
                (code, "code"),
                (link, "link"),
                (marker, "marker"),
            ] {
                if on {
                    bits.push(name);
                }
            }
            if bits.is_empty() {
                "text".to_string()
            } else {
                format!("text:{}", bits.join(","))
            }
        }
    }
}

fn render_line(out: &mut String, paint: &LinePaint) {
    let _ = write!(
        out,
        "line {} y={} height={} baseline={} caret_visible={} ",
        paint.line, paint.y, paint.height, paint.baseline, paint.caret_visible
    );
    match paint.caret {
        Some(caret) => {
            let _ = writeln!(
                out,
                "caret={},{},{},{}",
                caret.x, caret.y, caret.width, caret.height
            );
        }
        None => out.push_str("caret=none\n"),
    }
    for run in &paint.runs {
        let _ = writeln!(
            out,
            " run x={} width={} style={} text={}",
            run.x,
            run.width,
            style_name(run.style),
            quote(&run.text)
        );
    }
    for hit in &paint.hits {
        let _ = writeln!(
            out,
            " hit x={} width={} active={}",
            hit.x, hit.width, hit.active
        );
    }
    for span in &paint.selection {
        let _ = writeln!(out, " sel x={} width={}", span.x, span.width);
    }
    if let Some(composition) = &paint.composition {
        let _ = writeln!(
            out,
            " comp x={} width={} style={} text={}",
            composition.x,
            composition.width,
            style_name(composition.style),
            quote(&composition.text)
        );
    }
}

/// The deterministic rendering of one plan.
fn render_plan(plan: &PaintPlan) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "plan width={} height={}", plan.width, plan.height);
    match &plan.find {
        None => out.push_str("find none\n"),
        Some(find) => {
            let _ = writeln!(
                out,
                "find y={} height={} query={} replace={} replace_visible={} field={:?} \
                 match_count={} truncated={} active={:?} status={:?}",
                find.y,
                find.height,
                quote(&find.query),
                quote(&find.replace),
                find.replace_visible,
                find.field,
                find.match_count,
                find.truncated,
                find.active,
                find.status
            );
        }
    }
    for line in &plan.lines {
        render_line(&mut out, line);
    }
    out
}

/// The recorded scenarios: a fixture document with a selection, and the same
/// document with the find bar open.
fn scenarios() -> Vec<(&'static str, App<MockMetrics>)> {
    let text = fixture_text();

    let mut showcase = app_with(&text, 480.0, 400.0);
    let start = text.find("WYSIWYG editing").expect("fixture section");
    let end = text.find("Rich Markdown blocks").expect("fixture section");
    showcase
        .state_mut()
        .set_selection(Selection::new(Caret::before(start), Caret::before(end)));

    let mut find = app_with(&text, 480.0, 240.0);
    key_with(&mut find, Key::Char('f'), Modifiers::CTRL);
    find.handle(Event::Text("Kern".into()));

    vec![("showcase", showcase), ("find", find)]
}

/// The whole golden: one section per scenario.
fn render_golden() -> String {
    let mut out = String::from(
        "# kern-shell paint-plan golden v1\n\
         # Regenerate: cd windows && KERN_REGENERATE_GOLDEN=1 cargo test -p kern-shell \
         --test paint_plan_golden -- --ignored regenerate_paint_plan_golden\n",
    );
    for (name, app) in scenarios() {
        let plan = app.paint_plan();
        let _ = writeln!(out, "== scenario {name}");
        out.push_str(&render_plan(&plan));
    }
    out
}

#[test]
fn paint_plan_matches_the_golden() {
    let path = golden_path();
    let golden = std::fs::read_to_string(&path).unwrap_or_else(|err| {
        panic!(
            "read {}: {err} (regenerate with KERN_REGENERATE_GOLDEN=1 and the ignored \
             regenerate test)",
            path.display()
        )
    });
    let actual = render_golden();
    if golden == actual {
        return;
    }
    // Report the first differing line instead of two walls of text.
    let expected: Vec<&str> = golden.lines().collect();
    let actual_lines: Vec<&str> = actual.lines().collect();
    for (number, (expected, actual)) in expected.iter().zip(&actual_lines).enumerate() {
        assert_eq!(
            expected,
            actual,
            "{}:{} differs (regenerate the golden if the change is intended)",
            path.display(),
            number + 1
        );
    }
    assert_eq!(
        expected.len(),
        actual_lines.len(),
        "{}: plan length changed ({} -> {} lines)",
        path.display(),
        expected.len(),
        actual_lines.len()
    );
}

/// Rewrite the golden from the current plan. Ignored so a normal test run
/// never touches the checked-in file, and gated on an explicit environment
/// variable so a stale golden is only updated on purpose.
#[test]
#[ignore = "regenerates tests/golden/paint_plan.golden; run on purpose"]
fn regenerate_paint_plan_golden() {
    assert_eq!(
        std::env::var("KERN_REGENERATE_GOLDEN").as_deref(),
        Ok("1"),
        "refusing to rewrite {GOLDEN}: set KERN_REGENERATE_GOLDEN=1"
    );
    let path = golden_path();
    std::fs::create_dir_all(path.parent().expect("golden has a parent"))
        .expect("create golden dir");
    let tmp = path.with_extension("golden.tmp");
    std::fs::write(&tmp, render_golden()).expect("write temporary golden");
    std::fs::rename(&tmp, &path).expect("replace golden");
}
