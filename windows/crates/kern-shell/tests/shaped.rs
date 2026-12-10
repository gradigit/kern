//! Seeded randomized shaped metrics: the paint plan is exactly the layout.
//!
//! A deterministic shaping double gives clusters that join combining marks and
//! ZWJ sequences, advances that are not per-char and a run total with a kerning
//! residual. For random Markdown documents and widths, every painted line must
//! satisfy: the runs tile the line's visible text at the layout's own x
//! positions, the run widths sum to the line box width, and the caret x is the
//! layout's caret x.

mod common;

use std::ops::Range;

use kern_core::rng::SplitMix64;
use kern_core::WidgetKind;
use kern_layout::{Cluster, ShapedRun};
use kern_shell::{App, ConfigMetrics};
use kern_view::{MockMetrics, TextMetrics};

/// Deterministic shaping: a cluster joins a base with following combining
/// marks and ZWJ continuations; each cluster advances `4 + 2 * bytes` and the
/// run total kerns `0.5` off per junction, so no width is a per-char sum.
#[derive(Debug, Clone)]
struct ShapedMetrics {
    base: MockMetrics,
}

impl ShapedMetrics {
    fn new() -> Self {
        Self {
            base: MockMetrics::monospace(),
        }
    }
}

/// Whether `ch` continues the previous cluster.
fn continues_cluster(ch: char) -> bool {
    matches!(
        ch as u32,
        0x0300..=0x036F | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF | 0xFE20..=0xFE2F
    ) || ch == '\u{200D}'
}

impl TextMetrics for ShapedMetrics {
    fn advance(&self, ch: char) -> f32 {
        self.base.advance(ch)
    }

    fn widget_advance(&self, widget: &WidgetKind) -> f32 {
        self.base.widget_advance(widget)
    }

    fn line_height(&self) -> f32 {
        self.base.line_height()
    }

    fn ascent(&self) -> f32 {
        self.base.ascent()
    }

    fn break_opportunities(&self, text: &str) -> Vec<usize> {
        // Whitespace plus a UAX #14-style break after wide characters, so
        // breaks are not only the default rule.
        let mut breaks = Vec::new();
        for (offset, ch) in text.char_indices() {
            if ch.is_whitespace() || (ch as u32) >= 0x2E80 {
                breaks.push(offset + ch.len_utf8());
            }
        }
        breaks
    }

    fn cluster_starts(&self, text: &str) -> Vec<usize> {
        let mut starts = vec![0];
        for (offset, ch) in text.char_indices() {
            if offset > 0 && !continues_cluster(ch) {
                starts.push(offset);
            }
        }
        starts.push(text.len());
        starts.sort_unstable();
        starts.dedup();
        starts
    }

    fn shape(&self, text: &str) -> ShapedRun {
        let starts = self.cluster_starts(text);
        let mut clusters = Vec::new();
        for pair in starts.windows(2) {
            let (start, end) = (pair[0], pair[1]);
            clusters.push(Cluster {
                range: start..end,
                advance: 4.0 + 2.0 * (end - start) as f32,
            });
        }
        let sum: f32 = clusters.iter().map(|cluster| cluster.advance).sum();
        // A kerning residual per junction, bounded so it can never undercut
        // the last cluster (the shape contract: the last atom stays
        // non-negative).
        let last = clusters.last().map_or(0.0, |cluster| cluster.advance);
        let residual = (0.5 * clusters.len().saturating_sub(1) as f32).min(last);
        ShapedRun {
            clusters,
            advance: (sum - residual).max(0.0),
        }
    }
}

/// The settings seam: this double measures from its mock base, so a config
/// change (font size) applies to the base; tab width is not part of it.
impl ConfigMetrics for ShapedMetrics {
    fn with_config(&self, config: &kern_shell::Config) -> Option<Self> {
        Some(Self {
            base: self.base.with_config(config)?,
        })
    }
}

/// The UTF-16 slice of `text`, by code units.
fn utf16_slice(text: &str, range: Range<usize>) -> String {
    let mut out = String::new();
    let mut units = 0usize;
    for ch in text.chars() {
        let next = units + ch.len_utf16();
        if units >= range.start && next <= range.end {
            out.push(ch);
        }
        units = next;
    }
    out
}

/// Absolute width tolerance: shaped advances are fractional and the plan sums
/// segment differences while the layout sums atom advances.
fn tolerance(width: f32) -> f32 {
    1e-3 * width.max(1.0)
}

#[test]
fn seeded_shaped_plans_match_the_layout() {
    let mut rng = SplitMix64::new(0x5EED_2600);
    let widths = [40.0f32, 160.0, 480.0];
    for seed in 0..10u64 {
        let mut document_rng = SplitMix64::new(seed.wrapping_mul(7919).wrapping_add(13));
        let document = common::markdown_document(&mut document_rng);
        for _ in 0..3 {
            let width = widths[rng.below(widths.len())];
            let app = App::from_text(ShapedMetrics::new(), &document, width, 240.0);
            let plan = app.paint_plan();
            let layout = app.state().layout();
            let context = format!("seed {seed} width {width}");
            for paint in &plan.lines {
                let line = layout.line(paint.line).expect("a painted line exists");
                let map = layout
                    .block_display_map(line.block)
                    .expect("the line's block has a map");
                let stops = app.state().line_stops(paint.line).expect("line stops");
                // Every run starts where a stop says and paints non-empty text,
                // in order.
                let mut previous = f32::NEG_INFINITY;
                let mut width_sum = 0.0f32;
                let mut text = String::new();
                for run in &paint.runs {
                    assert!(run.x >= previous, "{context}: runs are ordered");
                    assert!(
                        stops.stops().iter().any(|stop| stop.x == run.x - line.x),
                        "{context}: run x {} is a stop x",
                        run.x
                    );
                    assert!(!run.text.is_empty(), "{context}: a run has text");
                    previous = run.x;
                    width_sum += run.width;
                    text.push_str(&run.text);
                }
                // The runs tile the line's width and its visible text.
                assert!(
                    (width_sum - line.width).abs() <= tolerance(line.width),
                    "{context}: run widths {width_sum} != line width {}",
                    line.width
                );
                if let Some(last) = paint.runs.last() {
                    assert!(
                        (last.x + last.width - line.x - line.width).abs() <= tolerance(line.width),
                        "{context}: the last run ends at the line width"
                    );
                }
                let visible = utf16_slice(
                    &map.display_text(),
                    line.content_display.start - map.display().start
                        ..line.content_display.end - map.display().start,
                );
                assert_eq!(text, visible, "{context}: runs paint the visible text");
            }
            // Caret x is the layout's caret x, exactly: both read the same
            // stop walk.
            let caret = plan.caret();
            let rect = app.state().caret_rect();
            assert_eq!(
                caret.is_some(),
                rect.is_some(),
                "{context}: both sides exist or neither"
            );
            if let (Some(caret), Some(rect)) = (caret, rect) {
                assert_eq!(caret.x, rect.x, "{context}: caret x");
                assert_eq!(caret.width, rect.width, "{context}: caret width");
            }
        }
    }
}

#[test]
fn shaped_find_hit_spans_cover_the_match_end() {
    // "e" + combining acute is one 10 px cluster. A query "e" ends inside it:
    // the span must still cover the cluster (After at the end), not collapse
    // to zero width.
    let mut app = App::from_text(ShapedMetrics::new(), "e\u{301}x and word", 400.0, 200.0);
    app.handle(kern_shell::Event::Key(
        kern_view::KeyEvent::new(kern_view::Key::Char('f')).with(kern_view::Modifiers::CTRL),
    ));
    app.handle(kern_shell::Event::Text("e".to_string()));
    let plan = app.paint_plan();
    let line = plan
        .lines
        .iter()
        .find(|line| line.line == 0)
        .expect("the shaped line is painted");
    assert_eq!(line.hits.len(), 1, "one match: {:?}", line.hits);
    assert_eq!(line.hits[0].x, 0.0);
    assert_eq!(
        line.hits[0].width, 10.0,
        "the whole shaped cluster is highlighted"
    );
}
