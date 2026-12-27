//! The styled shaping seam is transparent: a layout built through
//! `shape_styled`/`advance_styled` with their default implementations is
//! bit-for-bit the layout built through `shape`/`advance`.

mod common;

use common::index;
use kern_core::WidgetKind;
use kern_layout::{Cluster, Layout, MockMetrics, Point, ShapeStyle, ShapedRun, TextMetrics};

/// A metrics wrapper that routes every measurement through the styled hooks.
///
/// With the default `shape_styled`/`advance_styled` (which delegate to the
/// plain hooks) this must measure exactly like the wrapped metrics; any
/// difference would show up in the layout.
#[derive(Debug, Clone)]
struct Styled<M> {
    inner: M,
    style: ShapeStyle,
}

impl<M: TextMetrics> TextMetrics for Styled<M> {
    fn advance(&self, ch: char) -> f32 {
        self.inner.advance_styled(ch, self.style)
    }

    fn widget_advance(&self, widget: &WidgetKind) -> f32 {
        self.inner.widget_advance(widget)
    }

    fn line_height(&self) -> f32 {
        self.inner.line_height()
    }

    fn ascent(&self) -> f32 {
        self.inner.ascent()
    }

    fn shape(&self, text: &str) -> ShapedRun {
        self.inner.shape_styled(text, self.style)
    }
}

/// Every numeric field of every line, as bits: `PartialEq` on floats accepts
/// a sign-flipped zero, the bits do not.
fn line_bits<M: TextMetrics>(layout: &Layout<M>) -> Vec<Vec<u64>> {
    layout
        .lines()
        .iter()
        .map(|line| {
            vec![
                line.block as u64,
                line.line as u64,
                line.source.start as u64,
                line.source.end as u64,
                line.display.start as u64,
                line.display.end as u64,
                line.content_source.start as u64,
                line.content_source.end as u64,
                line.content_display.start as u64,
                line.content_display.end as u64,
                u64::from(line.x.to_bits()),
                u64::from(line.y.to_bits()),
                u64::from(line.width.to_bits()),
                u64::from(line.height.to_bits()),
                u64::from(line.baseline.to_bits()),
            ]
        })
        .collect()
}

/// Assert the two layouts are byte-identical: same lines (bitwise), blocks,
/// display range, total height and caret stops.
fn assert_same<A: TextMetrics, B: TextMetrics>(
    plain: &Layout<A>,
    styled: &Layout<B>,
    context: &str,
) {
    assert_eq!(plain.line_count(), styled.line_count(), "{context}");
    assert_eq!(plain.block_count(), styled.block_count(), "{context}");
    assert_eq!(plain.display(), styled.display(), "{context}");
    assert_eq!(
        plain.total_height().to_bits(),
        styled.total_height().to_bits(),
        "{context}"
    );
    assert_eq!(line_bits(plain), line_bits(styled), "{context}");
    for (a, b) in plain.blocks().iter().zip(styled.blocks()) {
        assert_eq!(a.block, b.block, "{context}");
        assert_eq!(a.source, b.source, "{context}");
        assert_eq!(a.display, b.display, "{context}");
        assert_eq!(a.lines, b.lines, "{context}");
        assert_eq!(a.height.to_bits(), b.height.to_bits(), "{context}");
    }
    for line in 0..plain.line_count() {
        let a = plain.line_stops(line).expect("every line has stops");
        let b = styled.line_stops(line).expect("every line has stops");
        assert_eq!(a.stops(), b.stops(), "{context} line {line}");
        for (x, y) in a.stops().iter().zip(b.stops()) {
            assert_eq!(x.x.to_bits(), y.x.to_bits(), "{context} line {line}");
        }
    }
}

/// Documents covering every display-map construct, wide and combining chars,
/// tabs, definitions, tables, fences and emoji.
fn documents() -> Vec<String> {
    let mut documents = vec![
        String::new(),
        "one line".to_string(),
        "# heading\n\nparagraph with **strong**, *em*, `code` and [a link](https://example.com).\n"
            .to_string(),
        "> quote\n\n- item\n- item\n\n1. ordered\n\n![image](pic.png) tail\n".to_string(),
        "```rust\nfn main() {}\n```\n\n    indented code\n\n---\n".to_string(),
        "| a | b |\n|---|---|\n| 1 | 2 |\n\n[ref]: /url\n\nsee [ref]\n".to_string(),
        "é中🙂 e\u{301} x\u{0301}\u{0302} tab\there\r\ncrlf\r\n".to_string(),
        "averylongwordwithoutanyspaces averylongwordwithoutanyspaces".to_string(),
    ];
    // Pseudo-random Markdown mixing the fragments, seeded like the other
    // randomized suites.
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
    let mut rng = kern_core::rng::SplitMix64::new(0x00C0_FFEE);
    for _ in 0..6 {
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

#[test]
fn the_styled_seam_is_byte_identical() {
    let styles = [
        ShapeStyle::REGULAR,
        ShapeStyle::BOLD,
        ShapeStyle::ITALIC,
        ShapeStyle::MONOSPACE,
        ShapeStyle::from_set(kern_core::StyleSet::MATH),
        ShapeStyle {
            underline: true,
            ..ShapeStyle::REGULAR
        },
        ShapeStyle {
            bold: true,
            italic: true,
            underline: true,
            monospace: true,
            ..ShapeStyle::REGULAR
        },
    ];
    for document in documents() {
        let index = index(&document);
        for width in [0.5f32, 8.0, 32.0, 97.5, 400.0, f32::INFINITY] {
            for metrics in [MockMetrics::monospace(), MockMetrics::proportional()] {
                let plain = Layout::build_with_metrics(&index, width, metrics);
                for style in styles {
                    let styled = Layout::build_with_metrics(
                        &index,
                        width,
                        Styled {
                            inner: metrics,
                            style,
                        },
                    );
                    let context = format!("{document:?} width {width} {style:?}");
                    assert_same(&plain, &styled, &context);
                }
            }
        }
    }
}

/// Monospace whose bold face is twice as wide and whose italic is half.
#[derive(Debug, Clone, Copy)]
struct StyleSensitive(MockMetrics);

impl TextMetrics for StyleSensitive {
    fn advance(&self, ch: char) -> f32 {
        self.0.advance(ch)
    }

    fn advance_styled(&self, ch: char, style: ShapeStyle) -> f32 {
        let base = self.0.advance(ch);
        if style.bold {
            base * 2.0
        } else if style.italic {
            base * 0.5
        } else {
            base
        }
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

    fn shape_styled(&self, text: &str, style: ShapeStyle) -> ShapedRun {
        let clusters: Vec<Cluster> = text
            .char_indices()
            .map(|(offset, ch)| Cluster {
                range: offset..offset + ch.len_utf8(),
                advance: self.advance_styled(ch, style),
            })
            .collect();
        let advance = clusters
            .iter()
            .fold(0.0f32, |x, cluster| x + cluster.advance);
        ShapedRun { clusters, advance }
    }
}

#[test]
fn a_style_sensitive_backend_changes_layout() {
    let text = "**bold** plain";
    let document = index(text);
    let regular = Layout::build_with_metrics(&document, 1000.0, MockMetrics::monospace());
    let styled =
        Layout::build_with_metrics(&document, 1000.0, StyleSensitive(MockMetrics::monospace()));
    // "bold" is four bold chars (16 px), " plain" six regular ones (8 px).
    assert_eq!(styled.lines()[0].width, 4.0 * 16.0 + 6.0 * 8.0);
    assert_ne!(styled.lines()[0].width, regular.lines()[0].width);

    // Wrapping consumes the style too: at 47 px the regular line fits five
    // chars while only two bold ones fit.
    let regular_wrapped = Layout::build_with_metrics(&document, 47.0, MockMetrics::monospace());
    let styled_wrapped =
        Layout::build_with_metrics(&document, 47.0, StyleSensitive(MockMetrics::monospace()));
    assert!(styled_wrapped.line_count() > regular_wrapped.line_count());

    // Caret stops and hit testing agree with the styled advances: source 6 is
    // the end of "bold" (after the hidden opening markers) at 64 px, and the
    // point resolves back to it.
    assert_eq!(styled.caret_rect(6).unwrap().x, 64.0);
    assert_eq!(styled.offset_at_point(Point::new(64.0, 5.0)), Some(6));

    // A heading's block base is bold even though its text carries no inline
    // style.
    let heading = Layout::build_with_metrics(
        &index("# head"),
        1000.0,
        StyleSensitive(MockMetrics::monospace()),
    );
    assert_eq!(heading.lines()[0].width, 4.0 * 16.0);
}
