//! Data a UI Automation client can query without borrowing the UI thread.
//! A revision owns a copy-on-write rope snapshot. Only navigation methods
//! requiring the flat string model and full Value requests materialize it.

use kern_core::TextBuffer;
use kern_view::{EditorState, LineStop, Rect, TextMetrics};
use std::ops::Range;
use std::sync::OnceLock;

use super::TextSpan;

#[derive(Debug, Default)]
pub(crate) struct AccessibleText {
    pub(crate) buffer: TextBuffer,
    flat: OnceLock<String>,
}

impl AccessibleText {
    pub(crate) fn new(buffer: &TextBuffer) -> Self {
        Self {
            buffer: buffer.clone(),
            flat: OnceLock::new(),
        }
    }

    pub(crate) fn as_str(&self) -> &str {
        self.flat.get_or_init(|| self.buffer.to_string())
    }

    pub(crate) fn utf16(&self, byte: usize) -> usize {
        self.buffer.char_to_utf16(self.buffer.byte_to_char(byte))
    }

    pub(crate) fn document(&self) -> TextSpan {
        TextSpan::new(0, self.buffer.len_utf16())
    }

    fn chars(&self, span: TextSpan, max: i32) -> Range<usize> {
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

    pub(crate) fn read(&self, span: TextSpan, max: i32) -> String {
        self.buffer.slice(self.chars(span, max))
    }

    #[cfg(test)]
    pub(crate) fn is_materialized(&self) -> bool {
        self.flat.get().is_some()
    }
}

#[derive(Debug)]
struct Row {
    range: Range<usize>,
    rect: Rect,
    stops: Vec<LineStop>,
}

impl Row {
    fn x(&self, byte: usize, end: bool) -> f32 {
        if byte <= self.range.start {
            return self.rect.x;
        }
        if byte >= self.range.end {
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
        let rows = viewport
            .lines
            .filter_map(|i| {
                let line = layout.line(i)?;
                let y = state.line_y(line.y) - viewport.top;
                let top = y.max(0.);
                let bottom = (y + line.height).min(viewport.height);
                if bottom <= top {
                    return None;
                }
                Some(Row {
                    range: line.source,
                    rect: Rect::new(line.x, top, line.width, bottom - top),
                    stops: state.line_stops(i)?.stops().to_vec(),
                })
            })
            .collect();
        let caret = state.caret_rect().and_then(|mut rect| {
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
        let distance = |row: &Row| (row.rect.y - y).max(y - row.rect.bottom()).max(0.);
        let Some(row) = self
            .rows
            .iter()
            .min_by(|a, b| distance(a).total_cmp(&distance(b)))
        else {
            return self.caret.map_or(0, |(at, _)| at);
        };
        let x = x - row.rect.x;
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
                rectangles.push(Rect::new(
                    row.x(bytes.start, false),
                    row.rect.y,
                    1.,
                    row.rect.height,
                ));
                break;
            }
            if row.range.start >= bytes.end || bytes.start >= row.range.end {
                continue;
            }
            let left = row.x(bytes.start, false).max(0.);
            let right = row.x(bytes.end, true).min(self.width);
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
        assert!(!text.is_materialized());
        assert_eq!(text.as_str(), raw);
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
