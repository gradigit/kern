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
use kern_layout::{FixtureCluster, MetricsFixture, ReplayMetrics, ShapeStyle};
use kern_shell::{App, Config, Event, LinePaint, MouseEvent, MouseKind, PaintPlan, Style};
use kern_view::{Caret, Composition, Key, MockMetrics, Modifiers, Selection};

/// Fixture document the plan is recorded for.
const FIXTURE: &str = "test-fixtures/readme-showcase.md";
/// Golden file, relative to this crate.
const GOLDEN: &str = "tests/golden/paint_plan.golden";
/// Shaped-metrics golden file, relative to this crate.
const SHAPED_GOLDEN: &str = "tests/golden/paint_plan_shaped.golden";

/// The shaped run the plan is recorded with: "e" + combining acute is one
/// two-unit cluster, "AV" kerns (10 px for two clusters) and the run total is
/// one pixel less than the cluster sum. Replayed through the public
/// `ReplayMetrics` testkit exactly like a recording from a shaping backend.
fn replay_metrics() -> ReplayMetrics {
    ReplayMetrics::new(MetricsFixture {
        version: 1,
        text: "e\u{301}x AV".to_string(),
        run_advance: Some(33.0),
        clusters: vec![
            FixtureCluster {
                start: 0,
                end: 3,
                advance: 12.0,
            },
            FixtureCluster {
                start: 3,
                end: 4,
                advance: 8.0,
            },
            FixtureCluster {
                start: 4,
                end: 5,
                advance: 4.0,
            },
            FixtureCluster {
                start: 5,
                end: 7,
                advance: 10.0,
            },
        ],
        breaks: vec![4],
        line_height: 20.0,
        ascent: 15.0,
        space_advance: None,
    })
    .expect("the shaped fixture is valid")
}

/// The shaped scenario: a shaped line with a selection and an IME composition,
/// plus a widget line and a tab line measured by the same metrics.
fn shaped_app() -> App<ReplayMetrics> {
    let text = "e\u{301}x AV\n\n![img](pic.png) tail\n\n\t tab\n";
    let mut app = App::from_text(replay_metrics(), text, 240.0, 200.0);
    app.state_mut()
        .set_selection(Selection::new(Caret::before(0), Caret::before(4)));
    app.state_mut().set_composition(Some(Composition {
        range: 4..4,
        text: "AB".to_string(),
    }));
    app
}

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

fn shaped_golden_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(SHAPED_GOLDEN)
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

/// Hex form of a palette color: stable, unambiguous, complete.
fn color_hex(color: kern_shell::Color) -> String {
    format!("#{:02x}{:02x}{:02x}", color.r, color.g, color.b)
}

/// Stable name of a run style.
fn style_name(style: Style) -> String {
    match style {
        Style::Syntax(role) => format!("syntax-{role:?}"),
        Style::Widget => "widget".to_string(),
        Style::Composition => "composition".to_string(),
        Style::Math { display } => format!("math{}", if display { "-block" } else { "" }),
        Style::DiagramLabel { edge } => {
            format!("diagram-label{}", if edge { "-edge" } else { "-node" })
        }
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

/// Stable name of a shaping style.
fn shape_name(shape: ShapeStyle) -> String {
    let mut bits = Vec::new();
    for (on, name) in [
        (shape.bold, "bold"),
        (shape.italic, "italic"),
        (shape.underline, "underline"),
        (shape.monospace, "mono"),
    ] {
        if on {
            bits.push(name);
        }
    }
    if bits.is_empty() {
        "regular".to_string()
    } else {
        bits.join("+")
    }
}

fn render_line(out: &mut String, paint: &LinePaint) {
    let _ = write!(
        out,
        "line {} x={} y={} height={} baseline={} caret_visible={} ",
        paint.line, paint.x, paint.y, paint.height, paint.baseline, paint.caret_visible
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
            " run x={} width={} style={} shape={} text={}",
            run.x,
            run.width,
            style_name(run.style),
            shape_name(run.shape),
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
    for diagram in &paint.diagrams {
        let _ = writeln!(
            out,
            " diagram x={} y={} width={} height={}",
            diagram.rect.x, diagram.rect.y, diagram.rect.width, diagram.rect.height
        );
        for node in &diagram.nodes {
            let _ = writeln!(
                out,
                "  node x={} y={} width={} height={} shape={:?}",
                node.rect.x, node.rect.y, node.rect.width, node.rect.height, node.shape
            );
        }
        for edge in &diagram.edges {
            let points: Vec<String> = edge
                .points
                .iter()
                .map(|point| format!("{},{}", point.x, point.y))
                .collect();
            let _ = writeln!(
                out,
                "  edge arrow={} dotted={} thick={} points={}",
                edge.arrow,
                edge.dotted,
                edge.thick,
                points.join(" ")
            );
        }
        for label in &diagram.labels {
            let _ = writeln!(
                out,
                "  label x={} y={} width={} edge={} text={}",
                label.x,
                label.y,
                label.width,
                label.edge,
                quote(&label.text)
            );
        }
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
    let colors: Vec<String> = kern_shell::Role::ALL
        .iter()
        .map(|role| color_hex(plan.palette.color(*role)))
        .collect();
    let _ = writeln!(out, "palette {}", colors.join(" "));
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
    match &plan.status {
        None => out.push_str("status none\n"),
        Some(status) => {
            let _ = writeln!(
                out,
                "status x={} y={} width={} height={}",
                status.rect.x, status.rect.y, status.rect.width, status.rect.height
            );
            for (label, value) in &status.items {
                let _ = writeln!(out, " item label={label} value={}", quote(value));
            }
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

    // A readable column pins the four window-space `line.x` paint sites: runs,
    // find hits, selection spans, the composition overlay and the caret. The
    // shift+click in the left margin clamps to the line start (the caret lands
    // at the column's left edge) while keeping the selection.
    let column_config = Config {
        readable_width: Some(300.0),
        ..Config::default()
    };
    let mut column = app_with(&text, 480.0, 400.0).with_config(column_config.clone());
    let start = text.find("WYSIWYG editing").expect("fixture section");
    let end = text.find("Rich Markdown blocks").expect("fixture section");
    column
        .state_mut()
        .set_selection(Selection::new(Caret::before(start), Caret::before(end)));
    key_with(&mut column, Key::Char('f'), Modifiers::CTRL);
    column.handle(Event::Text("Kern".into()));
    column.handle(Event::Mouse(MouseEvent {
        kind: MouseKind::Down,
        x: 20.0,
        y: 5.0,
        modifiers: Modifiers::SHIFT,
    }));
    let caret = column.state().caret().offset;
    column.state_mut().set_composition(Some(Composition {
        range: caret..caret,
        text: "AB".to_string(),
    }));

    // A plain margin click: the caret clamps to the first line's start, which
    // paints at the inset, not at x 0.
    let mut margin = app_with(&text, 480.0, 400.0).with_config(column_config);
    margin.handle(Event::Mouse(MouseEvent {
        kind: MouseKind::Down,
        x: 20.0,
        y: 5.0,
        modifiers: Modifiers::NONE,
    }));

    vec![
        ("showcase", showcase),
        ("find", find),
        ("column", column),
        ("column_margin_click", margin),
    ]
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

/// The shaped golden: the deterministic rendering of the shaped scenario.
///
/// The document is "e\u{301}x AV" (replayed exactly: a two-unit cluster, a
/// kerned pair and a run residual) followed by a widget line and a tab line,
/// with a selection and an IME composition on the shaped line.
fn render_shaped_golden() -> String {
    let mut out = String::from(
        "# kern-shell shaped paint-plan golden v1\n\
         # Regenerate: cd windows && KERN_REGENERATE_GOLDEN=1 cargo test -p kern-shell \
         --test paint_plan_golden -- --ignored regenerate_shaped_paint_plan_golden\n\
         # Metrics: ReplayMetrics over \"e\\u{301}x AV\" (clusters 12/8/4/10, run 33, breaks [4])\n",
    );
    let plan = shaped_app().paint_plan();
    out.push_str("== scenario shaped\n");
    out.push_str(&render_plan(&plan));
    out
}

/// Compare `actual` against the golden at `path`, reporting the first
/// differing line instead of two walls of text.
fn assert_matches_golden(path: &Path, actual: &str) {
    let golden = std::fs::read_to_string(path).unwrap_or_else(|err| {
        panic!(
            "read {}: {err} (regenerate with KERN_REGENERATE_GOLDEN=1 and the ignored \
             regenerate test)",
            path.display()
        )
    });
    if golden == *actual {
        return;
    }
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

#[test]
fn paint_plan_matches_the_golden() {
    assert_matches_golden(&golden_path(), &render_golden());
}

#[test]
fn shaped_paint_plan_matches_the_golden() {
    assert_matches_golden(&shaped_golden_path(), &render_shaped_golden());
}

/// Write `contents` to the golden at `path` through a temporary file. The
/// caller is an ignored, environment-gated test: a normal run never touches
/// the checked-in golden.
fn write_golden(path: &Path, contents: &str) {
    assert_eq!(
        std::env::var("KERN_REGENERATE_GOLDEN").as_deref(),
        Ok("1"),
        "refusing to rewrite {}: set KERN_REGENERATE_GOLDEN=1",
        path.display()
    );
    std::fs::create_dir_all(path.parent().expect("golden has a parent"))
        .expect("create golden dir");
    let tmp = path.with_extension("golden.tmp");
    std::fs::write(&tmp, contents).expect("write temporary golden");
    std::fs::rename(&tmp, path).expect("replace golden");
}

/// Rewrite the golden from the current plan. Ignored so a normal test run
/// never touches the checked-in file, and gated on an explicit environment
/// variable so a stale golden is only updated on purpose.
#[test]
#[ignore = "regenerates tests/golden/paint_plan.golden; run on purpose"]
fn regenerate_paint_plan_golden() {
    write_golden(&golden_path(), &render_golden());
}

/// Rewrite the shaped golden (same protocol).
#[test]
#[ignore = "regenerates tests/golden/paint_plan_shaped.golden; run on purpose"]
fn regenerate_shaped_paint_plan_golden() {
    write_golden(&shaped_golden_path(), &render_shaped_golden());
}
