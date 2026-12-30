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
use kern_layout::{
    Cluster, CountingMetrics, Layout, MockMetrics, Point, ShapedRun, StopAffinity, TextMetrics,
};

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

/// A shaping double that clusters *any* text: a base joins its following
/// combining marks and ZWJ continuations, each cluster advances
/// `4 + 2 * bytes` px, and the run total kerns half a pixel per junction
/// (bounded so the last cluster never goes negative).
#[derive(Debug, Clone)]
struct Clustered {
    base: MockMetrics,
}

impl Clustered {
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

impl TextMetrics for Clustered {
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
        // Whitespace plus a break after wide characters.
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
        let last = clusters.last().map_or(0.0, |cluster| cluster.advance);
        let residual = (0.5 * clusters.len().saturating_sub(1) as f32).min(last);
        ShapedRun {
            clusters,
            advance: (sum - residual).max(0.0),
        }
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

/// A pseudo-random Markdown document, mixing constructs, wide chars, tabs and
/// line structure, so the stop walk is exercised over wrapping and hidden runs.
fn generated_documents() -> Vec<String> {
    use kern_core::rng::SplitMix64;
    const FRAGMENTS: &[&str] = &[
        "plain text ",
        "**strong** ",
        "*em* ",
        "`code` ",
        "[link](https://example.com) ",
        "![image](pic.png) ",
        "é中🙂 ",
        "e\u{301}combining ",
        "tab\there ",
        "a\r\nb\r\n",
        "> quote ",
        "- item ",
        "# heading ",
        "[ref]: /url\n",
        "```\ncode\n```\n",
        "| a | b |\n|---|---|\n| 1 | 2 |\n",
        "\n",
        "word ",
        "averylongwordwithoutanyspaces ",
        "trailing   ",
    ];
    let mut documents = vec![
        String::new(),
        "one line".to_string(),
        "a**b**c [x](u) ![i](p.png) \t z".to_string(),
    ];
    for seed in 0..6u64 {
        let mut rng = SplitMix64::new(seed.wrapping_mul(7919).wrapping_add(13));
        let mut document = String::new();
        for _ in 0..(8 + rng.below(20)) {
            document.push_str(FRAGMENTS[rng.below(FRAGMENTS.len())]);
            if rng.below(4) == 0 {
                document.push('\n');
            }
        }
        documents.push(document);
    }
    documents
}

/// The 3.8 MB benchmark fixture, LF-normalized (a Windows checkout with
/// `autocrlf` would otherwise change the display map).
fn fixture_text() -> String {
    const FIXTURE: &str = "test-fixtures/native-editor-benchmark.md";
    let start = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let path = start
        .ancestors()
        .find(|dir| dir.join(FIXTURE).is_file())
        .map(|root| root.join(FIXTURE))
        .unwrap_or_else(|| panic!("fixture {FIXTURE} not found above {}", start.display()));
    std::fs::read_to_string(path)
        .expect("read fixture")
        .replace("\r\n", "\n")
}

/// The stop walk over the real benchmark fixture: every line's stops span its
/// display range, x is monotone and ends at the line width, and every stop
/// source maps back to its display offset under the affinity it claims.
#[test]
fn stop_walk_agrees_with_line_boxes_on_the_fixture() {
    let document = fixture_text();
    let index = index(&document);
    let layout = Layout::build_with_metrics(&index, 400.0, MockMetrics::monospace());
    assert!(layout.line_count() > 100);
    for (line_index, line) in layout.lines().iter().enumerate() {
        let stops = layout.line_stops(line_index).expect("every line has stops");
        assert_eq!(
            stops.stops().first().unwrap().display,
            line.display.start,
            "line {line_index}"
        );
        assert_eq!(
            stops.stops().last().unwrap().display,
            line.display.end,
            "line {line_index}"
        );
        assert_eq!(stops.stops().last().unwrap().x, line.width);
        let map = layout.display_map(line.block).expect("block map");
        let mut previous = (0usize, f32::NEG_INFINITY);
        for stop in stops.stops() {
            assert!(stop.display >= previous.0, "display ordered: {stop:?}");
            assert!(stop.x >= previous.1, "x monotone: {stop:?}");
            previous = (stop.display, stop.x);
            let affinities: &[Affinity] = match stop.affinity {
                StopAffinity::Both => &[Affinity::Before, Affinity::After],
                StopAffinity::Before => &[Affinity::Before],
                StopAffinity::After => &[Affinity::After],
            };
            for &affinity in affinities {
                assert_eq!(
                    map.source_to_display(stop.source, affinity),
                    stop.display,
                    "line {line_index} {stop:?}"
                );
            }
        }
    }
}

/// The public stop walk agrees with the line boxes it was built for: it spans
/// exactly each line's display range, its x is monotone and ends at the line
/// width, every source offset maps back to its display with the stop's
/// affinity, and caret x is exactly the walk's x at every caret position.
fn check_stop_walk<M: TextMetrics>(document: &str, width: f32, metrics: M, check_caret: bool) {
    let index = index(document);
    let layout = Layout::build_with_metrics(&index, width, metrics);
    for (line_index, line) in layout.lines().iter().enumerate() {
        let stops = layout.line_stops(line_index).expect("every line has stops");
        assert!(!stops.stops().is_empty());
        let first = stops.stops().first().unwrap();
        let last = stops.stops().last().unwrap();
        assert_eq!(first.display, line.display.start, "{document:?} {width}");
        assert_eq!(last.display, line.display.end, "{document:?} {width}");
        assert_eq!(last.x, line.width, "{document:?} {width}");
        let mut previous = (0usize, f32::NEG_INFINITY);
        for stop in stops.stops() {
            assert!(stop.display >= previous.0, "display is ordered: {stop:?}");
            assert!(stop.x >= previous.1, "x is monotone: {stop:?}");
            assert!(stop.x <= line.width, "x stays on the line: {stop:?}");
            previous = (stop.display, stop.x);
        }
        // Every source offset of a stop is a real preimage of its display
        // offset under the affinity it claims.
        let map = layout.display_map(line.block).expect("block map");
        for stop in stops.stops() {
            let affinities: &[Affinity] = match stop.affinity {
                StopAffinity::Both => &[Affinity::Before, Affinity::After],
                StopAffinity::Before => &[Affinity::Before],
                StopAffinity::After => &[Affinity::After],
            };
            for &affinity in affinities {
                assert_eq!(
                    map.source_to_display(stop.source, affinity),
                    stop.display,
                    "{document:?} {width} {stop:?}"
                );
            }
        }
        if !check_caret {
            continue;
        }
        // Caret x is the walk's x (it resolves display offsets and line
        // ownership; the independent oracle below checks the widths).
        let source = map.block();
        for offset in source.clone() {
            if !document.is_char_boundary(offset) {
                continue;
            }
            for affinity in [Affinity::Before, Affinity::After] {
                let display = map.normalize_caret_position(map.source_to_display(offset, affinity));
                let rect = match layout.caret_rect_with(offset, affinity) {
                    Some(rect) => rect,
                    None => continue,
                };
                // At a shared boundary the affinity picks the line: compare
                // against the stops of the line the caret actually paints on
                // (identified by its top).
                if rect.y != line.y {
                    continue;
                }
                assert_eq!(
                    rect.x - line.x,
                    stops.x_at_with(display, affinity),
                    "{document:?} {width} offset {offset} {affinity:?}"
                );
            }
        }
    }
}

#[test]
fn stop_walk_agrees_with_line_boxes() {
    for document in generated_documents() {
        for width in [0.5f32, 8.0, 32.0, 97.5, 400.0] {
            check_stop_walk(&document, width, MockMetrics::proportional(), true);
            // Multi-char clusters, a bounded kerning residual and wide-char
            // breaks: the walk must stay exact when clusters are not per char.
            check_stop_walk(&document, width, Clustered::new(), true);
        }
    }
}

/// The clustered metrics over a slice of the real fixture: the same
/// invariants at scale, with shaped clusters and a kerning residual.
#[test]
fn stop_walk_agrees_with_line_boxes_on_the_fixture_with_clusters() {
    let full = fixture_text();
    let mut end = 200_000.min(full.len());
    while !full.is_char_boundary(end) {
        end -= 1;
    }
    let document = &full[..end];
    for width in [97.5f32, 400.0] {
        check_stop_walk(document, width, Clustered::new(), false);
    }
}

/// Independent per-char oracle for the default metrics: the `(display, x)`
/// table of one visual line, built from the display entries - never from the
/// atom or stop walk. Tabs advance at the pen, widgets by their own advance,
/// hidden runs by nothing.
fn oracle_stops(
    map: &kern_core::DisplayMap,
    text: &str,
    line: &kern_layout::LineBox,
    metrics: &MockMetrics,
) -> Vec<(usize, f32)> {
    let mut out = vec![(line.display.start, 0.0f32)];
    let mut pen = 0.0f32;
    // Entry display ranges are in the map's own coordinate system, which for
    // a whole `Layout` is already absolute.
    let first = map
        .entries()
        .partition_point(|entry| entry.display.end <= line.display.start);
    for entry in &map.entries()[first..] {
        let entry_display = entry.display.clone();
        if entry_display.start >= line.display.end {
            break;
        }
        let start = entry_display.start.max(line.display.start);
        let end = entry_display.end.min(line.display.end);
        if start >= end {
            continue;
        }
        match &entry.kind {
            kern_core::DisplayKind::Text { .. } => {
                // Entries of a whole-`Layout` map are in absolute source
                // coordinates (the block start is already folded in).
                let entry_source = entry.source.clone();
                let source_start = map
                    .display_to_source_with(start, Affinity::Before)
                    .clamp(entry_source.start, entry_source.end);
                let source_end = map
                    .display_to_source_with(end, Affinity::Before)
                    .clamp(entry_source.start, entry_source.end);
                let mut display = start;
                for ch in text[source_start..source_end].chars() {
                    let advance = if ch == '\t' {
                        metrics.tab_advance(pen)
                    } else {
                        metrics.advance(ch)
                    };
                    pen += advance;
                    display += ch.len_utf16();
                    out.push((display, pen));
                }
            }
            kern_core::DisplayKind::Widget { widget, .. } => {
                out.push((start, pen));
                pen += metrics.widget_advance(widget);
                out.push((end, pen));
            }
            kern_core::DisplayKind::Math { text, .. } => {
                // One atom for the whole formula: a stop at each end and the
                // shaped advance of the normalized text between them (the
                // default metrics ignore the shape style).
                out.push((start, pen));
                pen += text.chars().map(|ch| metrics.advance(ch)).sum::<f32>();
                out.push((end, pen));
            }
            kern_core::DisplayKind::Hidden(_)
            | kern_core::DisplayKind::LineBreak
            | kern_core::DisplayKind::MarkdownBreak { .. } => {}
        }
    }
    out
}

/// Pen x at `display` from an oracle table: the last stop at or before it.
fn oracle_x_at(oracle: &[(usize, f32)], display: usize) -> f32 {
    match oracle.binary_search_by_key(&display, |(offset, _)| *offset) {
        Ok(mut index) => {
            while oracle.get(index + 1).map(|(offset, _)| *offset) == Some(display) {
                index += 1;
            }
            oracle[index].1
        }
        Err(0) => 0.0,
        Err(index) => oracle[index - 1].1,
    }
}

/// The stop walk's x is the per-char geometry of an independent entry walk,
/// over generated documents with both mock flavours.
#[test]
fn stop_walk_matches_an_independent_per_char_oracle() {
    for document in generated_documents() {
        for width in [8.0f32, 32.0, 97.5, 400.0] {
            for metrics in [MockMetrics::monospace(), MockMetrics::proportional()] {
                let index = index(&document);
                let layout = Layout::build_with_metrics(&index, width, metrics);
                for (line_index, line) in layout.lines().iter().enumerate() {
                    let stops = layout.line_stops(line_index).expect("stops");
                    let map = layout.display_map(line.block).expect("block map");
                    let oracle = oracle_stops(map, &document, line, &metrics);
                    for stop in stops.stops() {
                        assert_eq!(
                            stop.x,
                            oracle_x_at(&oracle, stop.display),
                            "{document:?} {width} {stop:?}"
                        );
                    }
                    assert_eq!(
                        stops.stops().last().unwrap().x,
                        oracle.last().unwrap().1,
                        "line {line_index} of {document:?} at {width}"
                    );
                }
            }
        }
    }
}

/// The incremental view's stop walk is the whole layout's: same stops, same x,
/// same source offsets, after rebasing block-relative atoms to the document.
fn check_view<M: TextMetrics + Clone>(document: &str, width: f32, metrics: M) {
    use kern_layout::LayoutEngine;

    let index = index(document);
    let layout = Layout::build_with_metrics(&index, width, metrics.clone());
    let engine = LayoutEngine::new(&index, width, metrics);
    let view = engine.layout();
    assert_eq!(layout.line_count(), view.line_count(), "width {width}");
    for line in 0..layout.line_count() {
        let whole = layout.line_stops(line).expect("whole stops");
        let incremental = view.line_stops(line).expect("view stops");
        assert_eq!(
            whole.stops(),
            incremental.stops(),
            "line {line} width {width}"
        );
    }
}

#[test]
fn view_stop_walk_matches_the_whole_layout() {
    let document = "alpha **bold** beta\n\n![img](p.png) tail \t tab\n\nlast line é中🙂";
    for width in [16.0f32, 32.0, 97.5, 400.0] {
        check_view(document, width, MockMetrics::proportional());
        check_view(document, width, Clustered::new());
    }
}

#[test]
fn tab_advance_is_total_for_non_finite_pens() {
    let metrics = MockMetrics::monospace();
    assert_eq!(metrics.tab_advance(f32::INFINITY), 32.0);
    assert_eq!(metrics.tab_advance(f32::NEG_INFINITY), 32.0);
    assert_eq!(metrics.tab_advance(f32::NAN), 32.0);
}
