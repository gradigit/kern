//! Logical byte offsets remain the editing currency. Only visual movement
//! and point targeting use the order of the shaped clusters on screen.
use super::*;
use kern_layout::{LineBox, LineStop, StopAffinity};

fn at_edge(stop: LineStop, line: &LineBox) -> Caret {
    if stop.affinity == StopAffinity::After
        || (stop.affinity == StopAffinity::Both && stop.display == line.content_display.start)
    {
        Caret::after(stop.source)
    } else {
        Caret::before(stop.source)
    }
}

impl<M: TextMetrics + Clone> EditorState<M> {
    fn directional_stops(&self, row: usize, caret: Caret) -> Option<(LineBox, LineStops)> {
        let layout = self.layout();
        if layout.is_bidirectional(row) {
            return Some((layout.line(row)?, layout.line_stops(row)?));
        }
        let cell = layout.cell_at(row, caret.offset, caret.affinity)?;
        cell.stops
            .is_bidirectional()
            .then_some((cell.line, cell.stops))
    }

    /// Choose the edge adjacent to a pointer or vertical navigation target.
    /// `source` is the provisional logical hit used to locate a table cell.
    pub fn directional_hit(&self, row: usize, source: usize, point: Point) -> Option<Caret> {
        let layout = self.layout();
        if !layout.has_directional_text(layout.block_at_source(source)?) {
            return None;
        }
        let fallback = self.caret_in_cell(row, source, point.y);
        let (line, stops) = self.directional_stops(row, fallback)?;
        let edge = LineStops::hit_cluster(stops.stops(), point.x - line.x)?;
        Some(at_edge(edge, &line))
    }

    /// An arrow traverses one painted cluster. A logical boundary can
    /// appear at two x positions and a single x can have two source
    /// offsets. Take the exit edge of the cluster just traversed.
    pub(super) fn visual_step(&self, caret: Caret, right: bool, word: bool) -> Option<Caret> {
        let layout = self.layout();
        if self.blank.is_some()
            || !layout.has_directional_text(layout.block_at_source(caret.offset)?)
        {
            return None;
        }
        let row = self.painted_line(caret)?;
        let (line, stops) = self.directional_stops(row, caret)?;
        let x = self.caret_x(caret) - line.x;
        let mut best = f32::INFINITY;
        let mut target = None;
        for pair in stops.stops().windows(2) {
            let (a, b) = (pair[0], pair[1]);
            if a.display == b.display || a.x == b.x {
                continue;
            }
            let edge = if right == (a.x < b.x) { b } else { a };
            let delta = if right { edge.x - x } else { x - edge.x };
            if delta <= 0.01 || delta >= best {
                continue;
            }
            if word
                && edge.display != line.content_display.end
                && edge.display != line.content_display.start
            {
                let pos = edge.source;
                let buffer = self.index.text_buffer();
                if !self.char_at(pos).is_some_and(|ch| char_class(ch) == 0)
                    || buffer
                        .grapheme_heads_from_byte(pos, false)
                        .next()
                        .is_some_and(|(_, ch)| char_class(ch) == 0)
                {
                    continue;
                }
            }
            best = delta;
            target = Some(at_edge(edge, &line));
        }
        if let Some(next) = target {
            return Some(next);
        }
        // At a visual margin, continue in the paragraph's reading order.
        let forward = right != stops.is_rtl();
        let boundary = if forward {
            Caret::before(line.content_source.end)
        } else {
            Caret::after(line.content_source.start)
        };
        let across = Caret::new(
            boundary.offset,
            if forward {
                Affinity::After
            } else {
                Affinity::Before
            },
        );
        if self.painted_line(across).is_some_and(|i| i != row) {
            return Some(across);
        }
        if forward && boundary.offset == self.doc_end() || !forward && boundary.offset == 0 {
            return Some(caret);
        }
        Some(self.horizontal_step(boundary, forward))
    }

    pub(super) fn collapse_visually(&self, right: bool) -> Option<Caret> {
        let (a, b) = (self.selection.start(), self.selection.end());
        let layout = self.layout();
        if !layout.has_directional_text(layout.block_at_source(a.offset)?)
            || self.painted_line(a)? != self.painted_line(b)?
        {
            return None;
        }
        Some(if right == (self.caret_x(a) < self.caret_x(b)) {
            b
        } else {
            a
        })
    }
}
