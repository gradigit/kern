//! Multi-click gestures retain the first complete word or hard line,
//! including when dragging back through the initial press.
use super::*;

#[derive(Clone, Copy)]
pub(super) enum Unit {
    Word,
    Line,
}

#[derive(Clone, Copy)]
pub(super) struct UnitSelection {
    unit: Unit,
    origin: Selection,
    last: Selection,
    revision: u64,
    source: bool,
}

impl<M: TextMetrics + Clone> App<M> {
    #[cfg(windows)]
    pub(crate) fn can_scroll_selection(&self, y: f32) -> bool {
        if self.drag_anchor.is_none() || self.modal_open() {
            return false;
        }
        let metrics = self.scroll_metrics();
        (y < 0. && metrics.position > 0.)
            || (y > metrics.page && metrics.position + metrics.page < metrics.max)
    }

    #[cfg(windows)]
    pub(crate) fn cancel_selection_drag(&mut self) {
        self.drag_anchor = None;
    }

    /// Locate the actual painted character, including a wrapped cell or
    /// a right-to-left run. Outside the glyphs use the nearest caret.
    fn word_hit(&self, x: f32, y: f32) -> Option<std::ops::Range<usize>> {
        let Some(doc_y) = self.state.layout_y(y + self.state.scroll()) else {
            return self
                .state
                .blank_offset_at(y + self.state.scroll())
                .map(|at| self.state.word_range_at(at));
        };
        let layout = self.state.layout();
        let row = layout.line_at_y(doc_y)?;
        let segment = if let Some(mut cells) = layout.cell_lines(row) {
            cells.find_map(|cell| {
                let line = cell.line;
                if doc_y < line.y || doc_y >= line.bottom() {
                    return None;
                }
                cell.stops.segment_at_x(x - line.x)
            })
        } else {
            layout
                .line_stops(row)?
                .segment_at_x(x - layout.line(row)?.x)
        };
        match segment {
            Some(s) => Some(self.state.word_at_character(s.source.start)),
            None => self.offset_at(x, y).map(|at| self.state.word_range_at(at)),
        }
    }

    fn mouse_unit(&self, unit: Unit, x: f32, y: f32) -> Option<Selection> {
        let (range, affinity) = match unit {
            Unit::Word => (self.word_hit(x, y)?, Affinity::Before),
            Unit::Line => (
                self.state.line_range_at(self.line_start_at(x, y)),
                Affinity::After,
            ),
        };
        Some(Selection::new(
            Caret::before(range.start),
            Caret::new(range.end, affinity),
        ))
    }

    pub(super) fn select_unit(&mut self, unit: Unit, x: f32, y: f32) {
        let Some(target) = self.mouse_unit(unit, x, y) else {
            return;
        };
        self.state.set_selection(target);
        let origin = self.state.selection();
        self.drag_anchor = Some(origin.anchor);
        self.selected_unit = Some(UnitSelection {
            unit,
            origin,
            last: origin,
            revision: self.state.index().revision(),
            source: self.state.index().is_source(),
        });
    }

    pub(super) fn extend_unit(&mut self, x: f32, y: f32) -> bool {
        let Some(mut selected) = self.selected_unit else {
            return false;
        };
        if selected.last != self.state.selection()
            || selected.revision != self.state.index().revision()
            || selected.source != self.state.index().is_source()
        {
            self.selected_unit = None;
            return false;
        }
        let Some(target) = self.mouse_unit(selected.unit, x, y) else {
            return true;
        };
        let origin = selected.origin;
        let next = if target.anchor.offset < origin.anchor.offset {
            Selection::new(origin.head, target.anchor)
        } else if target.head.offset > origin.head.offset {
            Selection::new(origin.anchor, target.head)
        } else {
            origin
        };
        if next != selected.last {
            self.state.set_selection(next);
            selected.last = self.state.selection();
            self.selected_unit = Some(selected);
        }
        self.drag_anchor = Some(origin.anchor);
        true
    }
}
