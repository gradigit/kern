//! The public shaping hooks: break opportunities drive wrapping, cluster maps
//! make carets atomic, and wrappers forward the hooks.
//!
//! Replay and the fixture loader are dev-only test support (`src/replay.rs`),
//! covered by the crate's unit tests; here a small metrics double implements
//! the hooks like any external consumer would.

mod common;

use std::ops::Range;

use common::index;
use kern_core::{Affinity, WidgetKind};
use kern_layout::{Cluster, CountingMetrics, Layout, MockMetrics, Point, ShapedRun, TextMetrics};

/// A monospace mock with per-run shaped overrides, implemented through the
/// public trait exactly like an external shaping backend would.
#[derive(Debug, Clone)]
struct Shaped {
    base: MockMetrics,
    runs: Vec<(String, ShapedRun)>,
    breaks: Vec<(String, Vec<usize>)>,
}

impl Shaped {
    fn new() -> Self {
        Self {
            base: MockMetrics::monospace(),
            runs: Vec::new(),
            breaks: Vec::new(),
        }
    }

    fn run(mut self, text: &str, run: ShapedRun) -> Self {
        self.runs.push((text.to_string(), run));
        self
    }

    fn breaks(mut self, text: &str, breaks: Vec<usize>) -> Self {
        self.breaks.push((text.to_string(), breaks));
        self
    }

    fn shaped(&self, text: &str) -> Option<&ShapedRun> {
        self.runs
            .iter()
            .find(|(run, _)| run == text)
            .map(|(_, run)| run)
    }
}

impl TextMetrics for Shaped {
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

    fn shape(&self, text: &str) -> ShapedRun {
        self.shaped(text)
            .cloned()
            .unwrap_or_else(|| self.base.shape(text))
    }

    fn break_opportunities(&self, text: &str) -> Vec<usize> {
        self.breaks
            .iter()
            .find(|(run, _)| run == text)
            .map(|(_, breaks)| breaks.clone())
            .unwrap_or_else(|| self.base.break_opportunities(text))
    }
}

/// Content source ranges of every visual line.
fn sources<M: TextMetrics>(layout: &Layout<M>) -> Vec<Range<usize>> {
    layout
        .lines()
        .iter()
        .map(|line| line.content_source.clone())
        .collect()
}

#[test]
fn custom_break_opportunities_move_the_break() {
    // Width 20 fits two 8 px atoms: the default (no opportunity inside the
    // word) hard-breaks at the overflow.
    let index = index("abcd");
    let default = Layout::build_with_metrics(&index, 20.0, MockMetrics::monospace());
    assert_eq!(sources(&default), vec![0..2, 2..4]);

    // A metrics allowing a break after the third char lets that atom hang
    // past the width (like whitespace) and the fourth starts a new line.
    let shaped = Shaped::new().breaks("abcd", vec![3]);
    let layout = Layout::build_with_metrics(&index, 20.0, shaped);
    assert_eq!(sources(&layout), vec![0..3, 3..4]);
}

#[test]
fn a_break_inside_a_cluster_applies_after_it() {
    // "e" + combining acute + "ee": the first cluster owns the mark.
    let text = "e\u{301}ee";
    let shaped = Shaped::new()
        .run(
            text,
            ShapedRun::from_clusters([(0..3, 16.0), (3..4, 8.0), (4..5, 8.0)]),
        )
        // Inside the first cluster: a break may not split it, so it is taken
        // after the cluster.
        .breaks(text, vec![1]);
    // Width 24 fits two clusters; the snapped opportunity is the break point
    // when the third overflows.
    let layout = Layout::build_with_metrics(&index(text), 24.0, shaped);
    assert_eq!(sources(&layout), vec![0..3, 3..5]);
}

#[test]
fn cluster_maps_are_atomic_for_carets() {
    let text = "e\u{301}x";
    let shaped = Shaped::new().run(text, ShapedRun::from_clusters([(0..3, 16.0), (3..4, 8.0)]));
    let layout = Layout::build_with_metrics(&index(text), 1000.0, shaped);
    assert_eq!(layout.lines().len(), 1);
    // Stops are cluster boundaries only: 0, 16 (after e+mark), 24.
    assert_eq!(layout.caret_rect(0).unwrap().x, 0.0);
    // An offset inside the cluster paints at its start (Before) or end
    // (After), never between base and mark.
    assert_eq!(layout.caret_rect(1).unwrap().x, 0.0);
    assert_eq!(layout.caret_rect_with(1, Affinity::After).unwrap().x, 16.0);
    assert_eq!(layout.caret_rect(3).unwrap().x, 16.0);
    assert_eq!(layout.caret_rect(4).unwrap().x, 24.0);
    // Every click resolves to a cluster boundary, never to the mark.
    for step in 0..=48 {
        let x = step as f32 / 2.0;
        let source = layout.offset_at_point(Point::new(x, 5.0)).unwrap();
        assert!([0, 3, 4].contains(&source), "x {x} resolved to {source}");
    }
}

#[test]
fn a_zwj_emoji_sequence_is_one_cluster() {
    let family = "👨\u{200D}👩\u{200D}👧";
    let shaped = Shaped::new().run(family, ShapedRun::from_clusters([(0..family.len(), 32.0)]));
    let layout = Layout::build_with_metrics(&index(family), 1000.0, shaped);
    assert_eq!(layout.lines().len(), 1);
    assert_eq!(layout.lines()[0].width, 32.0);
    // Every interior offset paints at one of the cluster's two edges.
    for (offset, _) in family.char_indices().skip(1) {
        assert_eq!(layout.caret_rect(offset).unwrap().x, 0.0, "offset {offset}");
        assert_eq!(
            layout.caret_rect_with(offset, Affinity::After).unwrap().x,
            32.0,
            "offset {offset}"
        );
    }
    // Clicking anywhere resolves to a cluster boundary.
    for step in 0..=64 {
        let x = step as f32 / 2.0;
        let source = layout.offset_at_point(Point::new(x, 5.0)).unwrap();
        assert!(
            source == 0 || source == family.len(),
            "x {x} resolved to {source}"
        );
    }
}

#[test]
fn a_cluster_wider_than_the_width_overflows_alone() {
    let text = "e\u{301}";
    let shaped = Shaped::new().run(text, ShapedRun::from_clusters([(0..text.len(), 100.0)]));
    let layout = Layout::build_with_metrics(&index(text), 10.0, shaped);
    assert_eq!(layout.lines().len(), 1, "a cluster is never split");
    assert_eq!(layout.lines()[0].width, 100.0);
}

#[test]
fn a_tab_stays_its_own_atom_inside_a_declared_cluster() {
    // The declared cluster spans the tab, but tab stops are position
    // dependent, so layout forces a boundary around it.
    let shaped = Shaped::new().run("a\tb", ShapedRun::from_clusters([(0..3, 48.0)]));
    let layout = Layout::build_with_metrics(&index("a\tb"), 1000.0, shaped);
    // 8 + tab to the 32 px stop + 8.
    assert_eq!(layout.lines()[0].width, 40.0);
}

#[test]
fn counting_metrics_forwards_the_shaping_hooks() {
    let shaped = Shaped::new()
        .run("ab", ShapedRun::from_clusters([(0..2, 20.0)]))
        .breaks("ab", vec![2]);
    let counting = CountingMetrics::new(shaped);
    assert_eq!(
        counting.shape("ab"),
        ShapedRun::from_clusters([(0..2, 20.0)])
    );
    assert_eq!(counting.break_opportunities("ab"), vec![2]);
    assert_eq!(
        counting.shape("ab").clusters,
        vec![Cluster {
            range: 0..2,
            advance: 20.0,
        }]
    );
    assert_eq!(
        counting.counts().chars,
        4,
        "two shapes count two chars each"
    );
}

#[test]
fn a_run_only_metrics_still_kerns() {
    // The default `shape` takes its total from `run_advance`, so a backend
    // that only knows whole-run widths already gets correct run ends.
    struct RunOnly(MockMetrics);
    impl TextMetrics for RunOnly {
        fn advance(&self, ch: char) -> f32 {
            self.0.advance(ch)
        }
        fn widget_advance(&self, widget: &WidgetKind) -> f32 {
            self.0.widget_advance(widget)
        }
        fn line_height(&self) -> f32 {
            self.0.line_height()
        }
        fn ascent(&self) -> f32 {
            self.0.ascent()
        }
        fn run_advance(&self, text: &str) -> f32 {
            if text == "AV" {
                10.0 // A and V kern together
            } else {
                self.0.run_advance(text)
            }
        }
    }
    let layout =
        Layout::build_with_metrics(&index("AV"), 1000.0, RunOnly(MockMetrics::monospace()));
    assert_eq!(layout.lines()[0].width, 10.0);
}

#[test]
fn tab_advance_is_total_for_non_finite_pens() {
    let metrics = MockMetrics::monospace();
    assert_eq!(metrics.tab_advance(f32::INFINITY), 32.0);
    assert_eq!(metrics.tab_advance(f32::NEG_INFINITY), 32.0);
    assert_eq!(metrics.tab_advance(f32::NAN), 32.0);
}
