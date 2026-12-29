//! Data a UI Automation client can query without borrowing the UI thread.
//! A revision owns only a copy-on-write rope snapshot. Navigation uses
//! its tree directly. The native provider writes results into COM storage.

use kern_core::TextBuffer;
use kern_view::{EditorState, LineStop, LineStops, Rect, TextMetrics};
use std::ops::Range;

use super::TextSpan;

#[derive(Debug, Default)]
pub(crate) struct AccessibleText {
    pub(crate) buffer: TextBuffer,
}

impl AccessibleText {
    pub(crate) fn new(buffer: &TextBuffer) -> Self {
        Self {
            buffer: buffer.clone(),
        }
    }

    pub(crate) fn utf16(&self, byte: usize) -> usize {
        self.buffer.char_to_utf16(self.buffer.byte_to_char(byte))
    }

    pub(crate) fn document(&self) -> TextSpan {
        TextSpan::new(0, self.buffer.len_utf16())
    }

    pub(crate) fn chars(&self, span: TextSpan, max: i32) -> Range<usize> {
        let span = span.normalized();
        let end = if max < 0 {
            span.end
        } else {
            span.end.min(span.start.saturating_add(max as usize))
        };
        let start_char = self.buffer.utf16_to_char(span.start);
        let mut end_char = self.buffer.utf16_to_char(end);
        // As for TextSpan::text, finish a pair when the requested unit
        // count ends between its high and low surrogate.
        if end_char < self.buffer.len_chars() && self.buffer.char_to_utf16(end_char) < end {
            end_char += 1;
        }
        start_char..end_char.max(start_char)
    }

    pub(crate) fn bytes(&self, span: TextSpan) -> Range<usize> {
        let range = self.chars(span, -1);
        self.buffer.char_to_byte(range.start)..self.buffer.char_to_byte(range.end)
    }

    #[cfg(test)]
    pub(crate) fn read(&self, span: TextSpan, max: i32) -> String {
        self.buffer.slice(self.chars(span, max))
    }
}

#[derive(Debug)]
struct Row {
    range: Range<usize>,
    rect: Rect,
    region: Rect,
    stops: Vec<LineStop>,
    directional: bool,
}

impl Row {
    fn x(&self, byte: usize, end: bool) -> f32 {
        if !self.directional && byte <= self.range.start {
            return self.rect.x;
        }
        if !self.directional && byte >= self.range.end {
            return self.rect.right();
        }
        let next = self.stops.partition_point(|stop| stop.source < byte);
        let i = if end || self.stops.get(next).is_some_and(|stop| stop.source == byte) {
            next
        } else {
            next.saturating_sub(1)
        };
        self.stops
            .get(i)
            .map_or(self.rect.right(), |stop| self.rect.x + stop.x)
    }
}

/// Geometry is always in client pixels. Only the visible rows and their
/// grapheme stops are copied. No COM object holds editor metrics or an HWND.
#[derive(Debug, Default)]
pub(crate) struct VisibleText {
    rows: Vec<Row>,
    width: f32,
    caret: Option<(usize, Rect)>,
}

impl VisibleText {
    pub(crate) fn capture<M: TextMetrics + Clone>(state: &EditorState<M>) -> Self {
        let viewport = state.viewport();
        let layout = state.layout();
        let mut rows = Vec::new();
        for i in viewport.lines {
            let Some(line) = layout.line(i) else { continue };
            let y = state.line_y(line.y) - viewport.top;
            let top = y.max(0.);
            let bottom = (y + line.height).min(viewport.height);
            if bottom <= top {
                continue;
            }
            if let Some(cells) = layout.cell_lines(i) {
                let Some(dividers) = layout.table_dividers(line.block) else {
                    continue;
                };
                let view = layout.table_viewport(line.block);
                for cell in cells {
                    let start = y + (cell.line.y - line.y);
                    let end = (start + cell.line.height).min(bottom);
                    if end <= start.max(top) {
                        continue;
                    }
                    let left = cell.column.checked_sub(1).map_or(0., |c| dividers[c]);
                    let right = dividers.get(cell.column).copied().unwrap_or(line.width);
                    let (lo, hi) = view.map_or((line.x + left, line.x + right), |v| {
                        ((line.x + left).max(v.left), (line.x + right).min(v.right()))
                    });
                    if hi <= lo {
                        continue;
                    }
                    // Keep one stop on each side of the viewport for
                    // pointer affinity at a partially visible cluster.
                    let directional = cell.stops.is_bidirectional();
                    let stops = if view.is_some() && !directional {
                        let stops = cell.stops.stops();
                        let a = stops
                            .partition_point(|s| s.x + cell.line.x < lo)
                            .saturating_sub(1);
                        let b = (stops.partition_point(|s| s.x + cell.line.x <= hi) + 1)
                            .min(stops.len());
                        stops[a..b].to_vec()
                    } else {
                        cell.stops.into_stops()
                    };
                    rows.push(Row {
                        range: cell.line.source,
                        rect: Rect::new(
                            cell.line.x,
                            start.max(top),
                            cell.line.width,
                            end - start.max(top),
                        ),
                        region: Rect::new(lo, top, hi - lo, bottom - top),
                        directional,
                        stops,
                    });
                }
            } else if layout.table_viewport(line.block).is_some() {
                // A scrollable table with no cell lines here is its hidden
                // Markdown alignment rule. It has no visible text range.
                continue;
            } else if let Some(stops) = state.line_stops(i) {
                let rect = Rect::new(line.x, top, line.width, bottom - top);
                rows.push(Row {
                    range: line.source,
                    rect,
                    region: rect,
                    directional: stops.is_bidirectional(),
                    stops: stops.into_stops(),
                });
            }
        }
        let caret = state.caret_rect().and_then(|mut rect| {
            if layout
                .block_at_source(state.caret().offset)
                .and_then(|i| layout.table_viewport(i))
                .is_some_and(|v| rect.x < v.left || rect.x >= v.right())
            {
                return None;
            }
            rect.y -= viewport.top;
            let top = rect.y.max(0.);
            let height = rect.bottom().min(viewport.height) - top;
            if height <= 0. {
                return None;
            }
            Some((
                state.caret().offset,
                Rect::new(rect.x, top, rect.width.max(1.), height),
            ))
        });
        Self {
            rows,
            width: state.width(),
            caret,
        }
    }

    pub(crate) fn visible(&self) -> Range<usize> {
        if let (Some(first), Some(last)) = (self.rows.first(), self.rows.last()) {
            first.range.start..last.range.end
        } else {
            let at = self.caret.map_or(0, |(at, _)| at);
            at..at
        }
    }

    pub(crate) fn hit(&self, x: f32, y: f32) -> usize {
        let distance = |row: &Row| {
            let dy = (row.region.y - y).max(y - row.region.bottom()).max(0.);
            let dx = (row.region.x - x).max(x - row.region.right()).max(0.);
            let line = (row.rect.y - y).max(y - row.rect.bottom()).max(0.);
            (dy, dx, line)
        };
        let Some(row) = self.rows.iter().min_by(|a, b| {
            let a = distance(a);
            let b = distance(b);
            a.0.total_cmp(&b.0)
                .then_with(|| a.1.total_cmp(&b.1))
                .then_with(|| a.2.total_cmp(&b.2))
        }) else {
            return self.caret.map_or(0, |(at, _)| at);
        };
        let x = x.clamp(row.region.x, row.region.right()) - row.rect.x;
        if row.directional {
            if let Some(hit) = LineStops::hit_cluster(&row.stops, x) {
                return hit.source;
            }
        }
        row.stops
            .iter()
            .min_by(|a, b| (a.x - x).abs().total_cmp(&(b.x - x).abs()))
            .map_or(row.range.start, |s| s.source)
    }

    pub(crate) fn rectangles(&self, bytes: Range<usize>) -> Vec<Rect> {
        if bytes.is_empty() {
            if let Some((_, rect)) = self.caret.filter(|(at, _)| *at == bytes.start) {
                return vec![rect];
            }
        }
        let mut rectangles = Vec::new();
        for row in &self.rows {
            if bytes.is_empty() && (row.range.start..=row.range.end).contains(&bytes.start) {
                let x = row.x(bytes.start, false);
                if x < row.region.x || x > row.region.right() {
                    continue;
                }
                rectangles.push(Rect::new(x, row.rect.y, 1., row.rect.height));
                break;
            }
            if row.range.start >= bytes.end || bytes.start >= row.range.end {
                continue;
            }
            if row.directional {
                for span in LineStops::source_spans(&row.stops, bytes.clone()) {
                    let left = (row.rect.x + span.start).max(row.region.x).max(0.);
                    let right = (row.rect.x + span.end)
                        .min(row.region.right())
                        .min(self.width);
                    if right > left {
                        rectangles.push(Rect::new(left, row.rect.y, right - left, row.rect.height));
                    }
                }
                continue;
            }
            let left = row.x(bytes.start, false).max(row.region.x).max(0.);
            let right = row
                .x(bytes.end, true)
                .min(row.region.right())
                .min(self.width);
            if right > left {
                rectangles.push(Rect::new(left, row.rect.y, right - left, row.rect.height));
            }
        }
        rectangles
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kern_view::{Caret, MockMetrics};

    #[test]
    fn partial_reads_and_offsets_match_flat_text_without_flattening() {
        let raw = "a한🙂e\u{301}\r\nb";
        let mut buffer = TextBuffer::from_text(raw);
        let text = AccessibleText::new(&buffer);
        buffer.insert(0, "changed");
        for start in 0..=12 {
            for end in 0..=12 {
                for max in [-1, 0, 1, 3, 12] {
                    let span = TextSpan::new(start, end);
                    assert_eq!(
                        text.read(span, max),
                        span.text(raw, max),
                        "{span:?}, max {max}"
                    );
                    assert_eq!(&raw[text.bytes(span)], span.text(raw, -1));
                }
            }
        }
        assert_eq!(text.document(), TextSpan::document(raw));
        for byte in 0..=raw.len() {
            assert_eq!(text.utf16(byte), crate::a11y::byte_to_utf16(raw, byte));
        }
        assert_eq!(
            std::mem::size_of_val(&text),
            std::mem::size_of::<TextBuffer>()
        );
        assert!(text.buffer.eq_str(raw));
    }

    #[test]
    fn mixed_direction_ranges_keep_physical_edges_and_logical_offsets() {
        let app = crate::App::from_text(
            crate::TabbedMetrics::new(MockMetrics::monospace(), 4).with_document_layout(),
            "ab אב cd\n\nالعربية 2026",
            400.,
            480.,
        );
        let view = VisibleText::capture(app.state());
        let rects = view.rectangles(1..5);
        assert_eq!(rects.len(), 2);
        assert_eq!(rects[0].width, 16.);
        assert_eq!(rects[1].width, 8.);
        assert_eq!(view.hit(rects[1].right() - 1., rects[1].y + 1.), 3);
        assert_eq!(view.hit(rects[1].x + 1., rects[1].y + 1.), 5);
        let raw = app.text();
        let start = raw.find('ا').unwrap();
        let rect = view.rectangles(start..start + 2)[0];
        assert_eq!(view.hit(rect.right() - 1., rect.y + 1.), start);
        assert_eq!(view.hit(rect.x + 1., rect.y + 1.), start + 2);
        assert_eq!(view.rectangles(0..raw.len()).len(), 2);
    }

    #[test]
    fn wrapped_table_cells_keep_their_own_rectangles_and_hit_targets() {
        let raw = "| First | Second |\n|---|---|\n| one two three four five six | 한글 |\n";
        let app = crate::App::from_text(
            crate::TabbedMetrics::new(MockMetrics::monospace(), 4).with_document_layout(),
            raw,
            195.,
            900.,
        );
        let view = VisibleText::capture(app.state());
        let mut top = 0.;
        for word in ["one", "six", "한글"] {
            let pos = raw.find(word).unwrap();
            let rects = view.rectangles(pos..pos + word.len());
            assert_eq!(rects.len(), 1, "{word}");
            assert_eq!(view.hit(rects[0].x, rects[0].y + 1.), pos);
            match word {
                "one" => top = rects[0].y,
                "six" => assert!(rects[0].y > top),
                _ => assert_eq!(rects[0].y, top),
            }
        }
    }

    #[test]
    fn an_overflowing_table_clips_its_bounds_and_hit_tests_the_panned_cells() {
        let raw = format!(
            "| A | B |\n|---|---|\n| start {} | 한글 |\n",
            "long ".repeat(40)
        );
        let mut app = crate::App::from_text(
            crate::TabbedMetrics::new(MockMetrics::monospace(), 4).with_document_layout(),
            &raw,
            340.,
            720.,
        );
        let mut options = app.state().index().options();
        options.horizontal_tables = true;
        app.state_mut().set_document_options(options);
        let t = app.state().layout().table_viewport(0).unwrap();
        let start = raw.find("start").unwrap();
        let end = raw.find("한글").unwrap();
        let before = VisibleText::capture(app.state());
        assert!(before.rectangles(end..end + 6).is_empty());
        assert_eq!(before.rectangles(start..start + 5).len(), 1);
        app.state_mut().pan_table(0, t.extent());
        let view = VisibleText::capture(app.state());
        assert!(view.rectangles(start..start + 5).is_empty());
        assert!(view
            .rectangles(0..raw.len())
            .iter()
            .all(|r| r.x >= t.left && r.right() <= t.right() + 0.01));
        let rect = view.rectangles(end..end + 6)[0];
        assert_eq!(view.hit(rect.x, rect.y + 2.), end);
    }

    #[test]
    fn visible_text_reports_only_clipped_rows_and_maps_screen_hits() {
        let raw = "a🙂b\n\nnext line\n\n".repeat(150);
        let mut state = EditorState::new(
            kern_core::BlockIndex::new(&raw),
            250.,
            65.,
            MockMetrics::monospace(),
        );
        state.set_caret(Caret::before(1));
        let view = VisibleText::capture(&state);
        let rects = view.rectangles(1..5);
        assert_eq!(rects.len(), 1);
        assert_eq!(view.hit(rects[0].x, rects[0].y + 1.), 1);
        assert_eq!(view.hit(rects[0].right(), rects[0].y + 1.), 5);
        assert_eq!(view.rectangles(1..1).len(), 1);
        state.scroll_to(503.);
        let view = VisibleText::capture(&state);
        assert!(view.visible().start > 1 && view.visible().end < raw.len());
        assert!(view.rectangles(1..5).is_empty());
        let rects = view.rectangles(0..raw.len());
        assert!(!rects.is_empty());
        assert!(rects
            .iter()
            .all(|r| r.y >= 0. && r.bottom() <= 65.01 && r.right() <= 250.));
    }
}
