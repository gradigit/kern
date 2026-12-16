//! Widget geometry: the defaulted [`TextMetrics::widget_size`] hook and how a
//! tall widget reserves height in layout, the height summary and hit testing.

mod common;

use common::assert_tiling;
use kern_core::WidgetKind;
use kern_layout::{Layout, MockMetrics, Point, TextMetrics, WidgetSize};

/// Mock metrics with the widget hooks overridden: `advance` is what
/// `widget_advance` answers, `size` what `widget_size` answers.
#[derive(Debug, Clone)]
struct WidgetMetrics {
    base: MockMetrics,
    advance: f32,
    size: WidgetSize,
}

impl WidgetMetrics {
    fn new(advance: f32, size: WidgetSize) -> Self {
        Self {
            base: MockMetrics::monospace(),
            advance,
            size,
        }
    }
}

impl TextMetrics for WidgetMetrics {
    fn advance(&self, ch: char) -> f32 {
        self.base.advance(ch)
    }

    fn widget_advance(&self, _widget: &WidgetKind) -> f32 {
        self.advance
    }

    fn widget_size(&self, _widget: &WidgetKind) -> WidgetSize {
        self.size
    }

    fn line_height(&self) -> f32 {
        self.base.line_height()
    }

    fn ascent(&self) -> f32 {
        self.base.ascent()
    }
}

fn image() -> WidgetKind {
    WidgetKind::Image {
        destination: "pic.png".to_string(),
        title: None,
        alt: "pic".to_string(),
    }
}

/// Source range of the document's first widget, absolute.
///
/// A [`Layout`]'s display maps are built at absolute document ranges, so the
/// entry's source range is already absolute.
fn widget_range(layout: &Layout<impl TextMetrics>) -> std::ops::Range<usize> {
    for block in 0..layout.block_count() {
        let map = layout.display_map(block).expect("block map");
        for entry in map.entries() {
            if matches!(entry.kind, kern_core::DisplayKind::Widget { .. }) {
                return entry.source.clone();
            }
        }
    }
    panic!("document has no widget");
}

#[test]
fn a_tall_widget_grows_its_line_block_and_shifts_later_lines() {
    // 20px lines by default; the widget reserves 60px.
    let text = "before\n\n![pic](pic.png)\n\nafter";
    let metrics = WidgetMetrics::new(24.0, WidgetSize::new(24.0, 60.0));
    let layout = Layout::build_with_metrics(&kern_core::BlockIndex::new(text), 1000.0, metrics);
    assert_tiling(&layout);

    let widget = widget_range(&layout);
    let block = layout.block_at_source(widget.start).expect("widget block");
    let block_layout = &layout.blocks()[block];
    assert_eq!(block_layout.height, 60.0, "the widget line is 60px tall");

    // The line after the image block starts below the reserved height.
    let after = layout
        .lines()
        .iter()
        .find(|line| line.source.start > widget.end)
        .expect("a line after the image");
    assert_eq!(after.y, 80.0, "20 (before) + 60 (image)");

    // The summary agrees with the line boxes.
    assert_eq!(layout.total_height(), 100.0);
    assert_eq!(layout.summary().total(), 100.0);
}

#[test]
fn hit_testing_inside_the_reserved_height_maps_to_the_widget_line() {
    let text = "before\n\n![pic](pic.png)\n\nafter";
    let metrics = WidgetMetrics::new(24.0, WidgetSize::new(24.0, 60.0));
    let layout = Layout::build_with_metrics(&kern_core::BlockIndex::new(text), 1000.0, metrics);
    let widget = widget_range(&layout);
    // A point in the lower half of the tall band is still on the widget's line.
    let offset = layout
        .offset_at_point(Point::new(5.0, 50.0))
        .expect("a point inside the band hits");
    assert!(
        widget.start <= offset && offset <= widget.end,
        "{offset} not in {widget:?}"
    );
    // The caret at the widget start is on the same line and as tall as it.
    let caret = layout.caret_rect(widget.start).expect("caret");
    assert_eq!(caret.y, 20.0);
    assert_eq!(caret.height, 60.0);
}

#[test]
fn wrapping_uses_widget_size_width_not_widget_advance() {
    // `widget_advance` says 24 but `widget_size` says 100: a 100px-wide line
    // must wrap the widget alone, which only happens if layout reads the size.
    let text = "abcdef ![pic](pic.png)";
    let metrics = WidgetMetrics::new(24.0, WidgetSize::new(100.0, 20.0));
    let layout = Layout::build_with_metrics(&kern_core::BlockIndex::new(text), 90.0, metrics);
    assert_tiling(&layout);
    let widget = widget_range(&layout);
    let line = layout
        .lines()
        .iter()
        .find(|line| line.source.start <= widget.start && widget.end <= line.source.end)
        .expect("the widget's line");
    assert_eq!(line.width, 100.0, "the widget atom is 100px wide");
    assert!(
        line.source.start >= widget.start || line.source.end == widget.end,
        "the widget does not share its line with text that would overflow"
    );
}

#[test]
fn a_short_widget_keeps_the_line_height() {
    let text = "a ![pic](pic.png) b";
    let metrics = WidgetMetrics::new(24.0, WidgetSize::new(24.0, 5.0));
    let layout = Layout::build_with_metrics(&kern_core::BlockIndex::new(text), 1000.0, metrics);
    assert_tiling(&layout);
    for line in layout.lines() {
        assert_eq!(line.height, 20.0, "a short widget does not shrink the line");
    }
}

#[test]
fn a_malformed_widget_size_is_sanitized() {
    let text = "a ![pic](pic.png) b";
    for size in [
        WidgetSize::new(f32::NAN, f32::INFINITY),
        WidgetSize::new(-10.0, -4.0),
    ] {
        let metrics = WidgetMetrics::new(24.0, size);
        let layout = Layout::build_with_metrics(&kern_core::BlockIndex::new(text), 1000.0, metrics);
        assert_tiling(&layout);
        for line in layout.lines() {
            assert!(line.width.is_finite() && line.width >= 0.0);
            assert!(line.height.is_finite() && line.height > 0.0);
        }
    }
}

#[test]
fn the_default_widget_size_is_one_line() {
    let metrics = MockMetrics::monospace();
    let size = metrics.widget_size(&image());
    assert_eq!(size.width, MockMetrics::WIDGET_ADVANCE);
    assert_eq!(size.height, MockMetrics::LINE_HEIGHT);
}

/// A deterministic widget size derived from the destination, so a full and an
/// incremental layout with the same metrics agree without shared tables.
fn derived_size(widget: &WidgetKind) -> WidgetSize {
    let WidgetKind::Image { destination, .. } = widget else {
        return WidgetSize::new(1.0, 1.0);
    };
    let seed = destination
        .bytes()
        .fold(0usize, |sum, b| sum.wrapping_add(b as usize));
    WidgetSize::new(
        10.0 + (seed % 4) as f32 * 7.0,
        5.0 + (seed % 6) as f32 * 11.0,
    )
}

/// Tall-widget metrics for the randomized test.
#[derive(Debug, Clone)]
struct DerivedWidgetMetrics {
    base: MockMetrics,
}

impl TextMetrics for DerivedWidgetMetrics {
    fn advance(&self, ch: char) -> f32 {
        self.base.advance(ch)
    }

    fn widget_advance(&self, widget: &WidgetKind) -> f32 {
        derived_size(widget).width
    }

    fn widget_size(&self, widget: &WidgetKind) -> WidgetSize {
        derived_size(widget)
    }

    fn line_height(&self) -> f32 {
        self.base.line_height()
    }

    fn ascent(&self) -> f32 {
        self.base.ascent()
    }
}

#[test]
fn seeded_randomized_image_widgets_across_edits() {
    use kern_core::rng::SplitMix64;
    use kern_core::Reveal;
    use kern_layout::LayoutEngine;

    const FRAGMENTS: &[&str] = &[
        "![one](img1.png) ",
        "![two](long-name-two.png) ",
        "![three](a.png) ",
        "word ",
        "**bold** ",
        "`code` ",
        "\n",
        "\n\n",
        "> quote ",
        "- item ",
        "é中🙂 ",
    ];
    let mut rng = SplitMix64::new(0x00C0_FFEE_0042);
    let mut document = String::new();
    for _ in 0..30 {
        document.push_str(FRAGMENTS[rng.below(FRAGMENTS.len())]);
    }
    let mut index = kern_core::BlockIndex::new(&document);
    let metrics = DerivedWidgetMetrics {
        base: MockMetrics::monospace(),
    };
    let mut engine = LayoutEngine::new(&index, 180.0, metrics.clone());
    let mut saw_tall_line = false;
    for step in 0..40 {
        // A random edit in char space: insert a fragment or delete a short run.
        let len = index.text_buffer().len_chars();
        let at = if len == 0 { 0 } else { rng.below(len + 1) };
        if rng.below(2) == 0 {
            index.apply_edit(at..at, FRAGMENTS[rng.below(FRAGMENTS.len())]);
        } else {
            let end = (at + 1 + rng.below(8)).min(len);
            index.apply_edit(at..end, "");
        }
        engine.sync(&index, 180.0, Reveal::NONE);
        let view = engine.layout();
        let fresh = Layout::build_with_metrics(&index, 180.0, metrics.clone());
        assert_eq!(view.line_count(), fresh.line_count(), "step {step}");
        assert_eq!(view.total_height(), fresh.total_height(), "step {step}");
        for line in 0..view.line_count() {
            let incremental = view.line(line).expect("line");
            let full = fresh.line(line).expect("line");
            assert_eq!(incremental.source, full.source, "step {step} line {line}");
            assert_eq!(incremental.display, full.display, "step {step} line {line}");
            assert_eq!(incremental.y, full.y, "step {step} line {line}");
            assert_eq!(incremental.height, full.height, "step {step} line {line}");
            assert_eq!(incremental.width, full.width, "step {step} line {line}");
            saw_tall_line |= incremental.height > MockMetrics::LINE_HEIGHT;
        }
        // Hit testing stays inside the document for random points.
        let end_source = index.text_buffer().len_bytes();
        for _ in 0..10 {
            let point = Point::new(rng.below(400) as f32 - 50.0, rng.below(4000) as f32 - 100.0);
            let offset = fresh.offset_at_point(point).expect("offset");
            assert!(offset <= end_source, "step {step}: {offset} > {end_source}");
        }
    }
    assert!(
        saw_tall_line,
        "the document exercised a taller-than-line widget"
    );
}

/// A Mermaid widget is sized by the deterministic diagram layout, not by the
/// metrics' generic widget advance: the default `widget_size` hook knows the
/// diagram.
#[test]
fn a_mermaid_widget_reserves_the_diagram_size() {
    let source = "graph LR\n A[one] --> B[two]\n B --> C[three]";
    let diagram = kern_core::mermaid::parse(source).expect("diagram");
    let widget = WidgetKind::Mermaid {
        diagram: diagram.clone(),
    };
    let metrics = MockMetrics::monospace();
    let expected = kern_layout::layout_diagram(&diagram, &metrics, kern_layout::MAX_DIAGRAM_WIDTH);
    let size = metrics.widget_size(&widget);
    assert_eq!(size, expected.size());
    assert!(size.height > metrics.line_height(), "taller than one line");

    // In a document, the widget's line reserves exactly that height.
    let text = format!("before\n\n```mermaid\n{source}\n```\n\nafter");
    let layout = Layout::build_with_metrics(&kern_core::BlockIndex::new(&text), 1000.0, metrics);
    assert_tiling(&layout);
    let widget_line = layout
        .lines()
        .iter()
        .find(|line| line.height > layout.metrics().line_height())
        .expect("the diagram line");
    assert_eq!(widget_line.height, size.height);
}
