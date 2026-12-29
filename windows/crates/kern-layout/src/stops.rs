//! Caret stops: the public walk every consumer of caret geometry shares.
//!
//! A visual line is a sequence of atoms (shaped clusters, widgets, hidden runs,
//! tabs). A caret may only sit on an atom boundary, so the stops of a line are
//! exactly those boundaries with their pen x - computed once here and used by
//! hit testing ([`crate::Layout::caret_rect`], [`crate::LayoutView::caret_rect`])
//! and by the shell's paint plan (text runs, find spans, composition) instead of
//! re-deriving per-char geometry.
//!
//! Stops are in document coordinates when reached through a layout: source
//! byte offsets and display UTF-16 offsets. Several source offsets can share
//! one display offset (hidden Markdown runs have no display width); the first
//! stop of such a group answers the `Before` affinity, the last one answers
//! `After`.

use std::ops::Range;

use kern_core::Affinity;

use crate::layout::{atom_advance, Atom, LineBox};
use crate::metrics::TextMetrics;

/// Which caret affinity a [`LineStop`] answers.
///
/// When several source offsets share one display offset (a hidden run has no
/// display width), the display map resolves `Before` to the smallest preimage
/// and `After` to the largest. The stops of the group carry exactly that
/// information; a stop whose display offset has one source offset is `Both`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StopAffinity {
    /// The only source offset at this display offset: both affinities.
    Both,
    /// The smallest source preimage of the display offset (`Before`).
    Before,
    /// The largest source preimage of the display offset (`After`).
    After,
}

/// One caret stop of a visual line: an atom boundary with its geometry.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LineStop {
    /// Source byte offset at this stop, in the coordinate system of the
    /// layout that produced it (absolute for [`crate::Layout`]).
    pub source: usize,
    /// Display offset (UTF-16 units) of the stop, in the same coordinate
    /// system.
    pub display: usize,
    /// Pen x in pixels from the line's left edge.
    pub x: f32,
    /// Which affinity resolves to this stop when several share `display`.
    pub affinity: StopAffinity,
    /// Vertical extent of the widget atom at this stop, 0 for text.
    ///
    /// It is the height the layout reserved when it measured the widget, so a
    /// paint consumer draws the widget in exactly the cell the line height
    /// accounts for - never a fresh measurement that could disagree.
    pub widget_height: f32,
}

/// One drawable segment between two consecutive stops.
///
/// The source range runs from the largest source offset of the left stop's
/// display group to the smallest of the right one, so a segment never swallows
/// a hidden run: hidden text is the zero-width gap before it. `advance` is the
/// exact width the layout measured for the segment (`x` difference), tabs and
/// shaped clusters included.
#[derive(Debug, Clone, PartialEq)]
pub struct LineSegment {
    /// Source byte range of the segment.
    pub source: Range<usize>,
    /// Display range (UTF-16 units) of the segment; non-empty.
    pub display: Range<usize>,
    /// Left edge in pixels from the line's left edge.
    pub x: f32,
    /// Width in pixels: the exact advance the layout used.
    pub advance: f32,
    /// Vertical extent of the widget in this segment (0 for text): the height
    /// the layout reserved for it.
    pub widget_height: f32,
}

/// The caret stops of one visual line, in display order.
///
/// Cheap to clone: the stops are shared behind a reference count, so a cache
/// can hand out a value without copying the walk.
#[derive(Debug, Clone, PartialEq)]
pub struct LineStops {
    stops: std::rc::Rc<Vec<LineStop>>,
}

impl Default for LineStops {
    fn default() -> Self {
        Self {
            stops: std::rc::Rc::new(Vec::new()),
        }
    }
}

impl LineStops {
    pub(crate) fn rebased(&self, source: usize, display: usize) -> Self {
        if source == 0 && display == 0 {
            return self.clone();
        }
        let mut stops = self.stops.as_ref().clone();
        for stop in &mut stops {
            stop.source += source;
            stop.display += display;
        }
        Self {
            stops: std::rc::Rc::new(stops),
        }
    }

    /// Diagnostic heap usage of the shared stop list.
    pub(crate) fn heap_bytes(&self) -> usize {
        self.stops.capacity() * std::mem::size_of::<LineStop>()
    }

    /// The stops of `line` over `atoms`, in the atoms' coordinate system.
    ///
    /// `source_base` and `display_base` are added to every offset, which lets
    /// an incremental view rebase block-relative atoms to the document.
    pub(crate) fn from_atoms<M: TextMetrics>(
        atoms: &[Atom],
        line: &LineBox,
        metrics: &M,
        source_base: usize,
        display_base: usize,
    ) -> Self {
        // Seed with the line start: on a line with an empty display range (a
        // fence marker, a definition, a thematic break) no atom is visited,
        // and without the seed the walk would lose the smallest source
        // preimage - `source_at(Before)` would answer the line end. On a
        // normal line the seed collapses with the first atom's start.
        // Entries are `(source, display, x, widget height)`.
        let mut raw: Vec<(usize, usize, f32, f32)> =
            vec![(line.source.start, line.display.start, 0.0, 0.0)];
        // The atoms of earlier visual lines of the same display line are
        // skipped in O(log n) instead of walked: a wrapped display line must
        // not cost O(k) per visual line.
        let first = atoms.partition_point(|atom| atom.display.start < line.display.start);
        // Pen positions are line-local (tab stops restart at every visual
        // line).
        let mut x = 0.0f32;
        for atom in &atoms[first..] {
            if atom.display.start >= line.display.end {
                break;
            }
            raw.push((atom.source.start, atom.display.start, x, atom.widget_height));
            x += atom_advance(atom, x, metrics);
            raw.push((atom.source.end, atom.display.end, x, atom.widget_height));
        }
        // The content end is a stop of its own: for an empty display line (a
        // bare break) it is the only position before the break, and without it
        // the break end would own the line's single x.
        if line.content_display.end >= line.display.start
            && line.content_display.end < line.display.end
        {
            raw.push((line.content_source.end, line.content_display.end, x, 0.0));
        }
        raw.push((line.source.end, line.display.end, x, 0.0));
        Self {
            stops: std::rc::Rc::new(normalize(raw, source_base, display_base)),
        }
    }

    /// The stops, in display order.
    pub fn stops(&self) -> &[LineStop] {
        self.stops.as_slice()
    }

    /// Whether the line has no stops (never true for a walked line).
    pub fn is_empty(&self) -> bool {
        self.stops.is_empty()
    }

    /// Number of stops (duplicates at one display offset included).
    pub fn len(&self) -> usize {
        self.stops.len()
    }

    /// Pen x at `display`: the last stop at or before it (0 before the first).
    pub fn x_at(&self, display: usize) -> f32 {
        match self
            .stops
            .binary_search_by_key(&display, |stop| stop.display)
        {
            Ok(index) => {
                // Duplicates share one x; take the last for exactness.
                let mut last = index;
                while self.stops.get(last + 1).map(|stop| stop.display) == Some(display) {
                    last += 1;
                }
                self.stops[last].x
            }
            Err(0) => 0.0,
            Err(index) => self.stops[index - 1].x,
        }
    }

    /// Pen x at `display` with an explicit affinity.
    ///
    /// An exact stop wins for both affinities. An offset inside a cluster has no
    /// stop: `Before` paints at the cluster's start (the previous stop) and
    /// `After` at its end (the next one), never in between.
    pub fn x_at_with(&self, display: usize, affinity: Affinity) -> f32 {
        // First stop at or after the target: an exact stop wins for both
        // affinities, otherwise Before takes the previous one and After this
        // one (the end of the cluster the offset is inside).
        let next = self.stops.partition_point(|stop| stop.display < display);
        match self.stops.get(next) {
            Some(stop) if stop.display == display => stop.x,
            next_stop => match affinity {
                Affinity::Before => {
                    if next == 0 {
                        0.0
                    } else {
                        self.stops[next - 1].x
                    }
                }
                Affinity::After => next_stop
                    .map(|stop| stop.x)
                    .or_else(|| self.stops.last().map(|stop| stop.x))
                    .unwrap_or(0.0),
            },
        }
    }

    /// Source offset at an exact stop `display`, resolved by `affinity`.
    ///
    /// `Before` takes the first stop of the display group (the smallest
    /// preimage), `After` the last. `None` when no stop sits exactly there.
    pub fn source_at(&self, display: usize, affinity: Affinity) -> Option<usize> {
        let mut group = self.stops.iter().filter(|stop| stop.display == display);
        match affinity {
            Affinity::Before => group.next(),
            Affinity::After => group.next_back(),
        }
        .map(|stop| stop.source)
    }

    /// Display offset of the stop nearest to `x`.
    ///
    /// Ties go to the earlier stop for `Before` and the later one for `After`.
    pub fn nearest_display(&self, x: f32, affinity: Affinity) -> Option<usize> {
        let mut best: Option<(usize, f32)> = None;
        for stop in self.stops.iter() {
            let distance = (stop.x - x).abs();
            let better = match best {
                None => true,
                Some((_, best_distance)) => match affinity {
                    Affinity::Before => distance < best_distance,
                    Affinity::After => distance <= best_distance,
                },
            };
            if better {
                best = Some((stop.display, distance));
            }
        }
        best.map(|(display, _)| display)
    }

    /// Every drawable segment between consecutive stops, in display order.
    ///
    /// Groups of stops sharing one display offset collapse to their two edges
    /// (see [`LineSegment`]); the segment ending at the line break has zero
    /// advance and the break's source range. A widget segment carries the
    /// height the layout reserved for it.
    pub fn segments(&self) -> Vec<LineSegment> {
        let mut segments = Vec::new();
        let mut index = 0;
        while index < self.stops.len() {
            let display = self.stops[index].display;
            let x = self.stops[index].x;
            let mut end = index;
            while self.stops.get(end + 1).map(|stop| stop.display) == Some(display) {
                end += 1;
            }
            let source = self.stops[end].source;
            let widget_height = self.stops[index..=end]
                .iter()
                .map(|stop| stop.widget_height)
                .fold(0.0f32, f32::max);
            if let Some(next) = self.stops.get(end + 1) {
                segments.push(LineSegment {
                    source: source..next.source,
                    display: display..next.display,
                    x,
                    advance: next.x - x,
                    widget_height,
                });
            }
            index = end + 1;
        }
        segments
    }
}

/// Collapse raw `(source, display, x, widget height)` visits into stops: one
/// `Both` stop per unique boundary, or a `Before`/`After` pair when a display
/// offset has several source preimages.
fn normalize(
    raw: Vec<(usize, usize, f32, f32)>,
    source_base: usize,
    display_base: usize,
) -> Vec<LineStop> {
    let mut stops = Vec::with_capacity(raw.len());
    let mut index = 0;
    while index < raw.len() {
        let (_, display, x, _) = raw[index];
        let mut end = index;
        while raw.get(end + 1).map(|entry| entry.1) == Some(display) {
            end += 1;
        }
        let first = raw[index].0;
        let last = raw[end].0;
        let widget_height = raw[index..=end]
            .iter()
            .map(|entry| entry.3)
            .fold(0.0f32, f32::max);
        debug_assert!(
            first <= last,
            "source offsets at one display offset are ordered"
        );
        debug_assert!(
            raw[index..=end].iter().all(|entry| entry.2 == x),
            "one display offset has one pen x"
        );
        let display = display + display_base;
        if first == last {
            stops.push(LineStop {
                source: first + source_base,
                display,
                x,
                affinity: StopAffinity::Both,
                widget_height,
            });
        } else {
            stops.push(LineStop {
                source: first + source_base,
                display,
                x,
                affinity: StopAffinity::Before,
                widget_height,
            });
            stops.push(LineStop {
                source: last + source_base,
                display,
                x,
                affinity: StopAffinity::After,
                widget_height,
            });
        }
        index = end + 1;
    }
    stops
}

#[cfg(test)]
mod tests {
    use kern_core::BlockIndex;

    use super::*;
    use crate::layout::Layout;
    use crate::replay::{ShapedEntry, ShapedMockMetrics};

    fn stops(text: &str, width: f32) -> Vec<(LineBox, LineStops)> {
        let layout = Layout::build(&BlockIndex::new(text), width);
        layout
            .lines()
            .iter()
            .enumerate()
            .map(|(index, line)| {
                (
                    line.clone(),
                    layout.line_stops(index).expect("line has stops"),
                )
            })
            .collect()
    }

    #[test]
    fn a_plain_line_stops_at_every_cluster_boundary() {
        let walked = stops("ab", 1000.0);
        assert_eq!(walked.len(), 1);
        let stops = &walked[0].1;
        assert_eq!(
            stops
                .stops()
                .iter()
                .map(|stop| (stop.source, stop.display, stop.x))
                .collect::<Vec<_>>(),
            vec![(0, 0, 0.0), (1, 1, 8.0), (2, 2, 16.0)]
        );
        assert!(stops
            .stops()
            .iter()
            .all(|stop| stop.affinity == StopAffinity::Both));
    }

    #[test]
    fn a_hidden_run_gives_before_and_after_stops() {
        // "a**b**c": the two "**" runs are hidden (zero display width), so
        // display 1 has two source preimages: 1 (Before) and 3 (After).
        let walked = stops("a**b**c", 1000.0);
        assert_eq!(walked.len(), 1);
        let stops = &walked[0].1;
        let group: Vec<&LineStop> = stops
            .stops()
            .iter()
            .filter(|stop| stop.display == 1)
            .collect();
        assert_eq!(group.len(), 2, "{:?}", stops.stops());
        assert_eq!(group[0].source, 1);
        assert_eq!(group[0].affinity, StopAffinity::Before);
        assert_eq!(group[1].source, 3);
        assert_eq!(group[1].affinity, StopAffinity::After);
        assert_eq!(stops.source_at(1, Affinity::Before), Some(1));
        assert_eq!(stops.source_at(1, Affinity::After), Some(3));
        // The segments never swallow the hidden source: the second segment
        // starts after it.
        let segments = stops.segments();
        assert_eq!(segments[0].source, 0..1);
        assert_eq!(segments[0].display, 0..1);
        assert_eq!(segments[1].source, 3..4);
        assert_eq!(segments[1].display, 1..2);
    }

    #[test]
    fn a_zero_display_line_keeps_both_source_preimages() {
        // A fence line is entirely hidden: its display range is empty while its
        // source range is not, so display 0 has many preimages and Before/After
        // must pick the two ends.
        let walked = stops("```\n```\n", 1000.0);
        let (line, stops) = &walked[0];
        assert_eq!(line.display, 0..0, "the fence line has no display width");
        assert!(!line.source.is_empty());
        assert_eq!(
            stops.source_at(0, Affinity::Before),
            Some(line.source.start)
        );
        assert_eq!(stops.source_at(0, Affinity::After), Some(line.source.end));
    }

    #[test]
    fn a_shaped_cluster_has_no_interior_stop() {
        let text = "e\u{301}x";
        let metrics = ShapedMockMetrics::new().with_entry(ShapedEntry::new(
            text,
            crate::metrics::ShapedRun::from_clusters([(0..3, 16.0), (3..4, 8.0)]),
        ));
        let layout = Layout::build_with_metrics(&BlockIndex::new(text), 1000.0, metrics);
        let stops = layout.line_stops(0).expect("stops");
        let displays: Vec<usize> = stops.stops().iter().map(|stop| stop.display).collect();
        // The cluster is two display units wide: no stop at display 1.
        assert_eq!(displays, vec![0, 2, 3]);
        assert_eq!(stops.x_at_with(1, Affinity::Before), 0.0);
        assert_eq!(stops.x_at_with(1, Affinity::After), 16.0);
    }

    #[test]
    fn segments_tile_the_line_content_and_sum_to_its_width() {
        for text in [
            "plain words here",
            "a**b**c and [link](u) then ![img](p.png)",
            "tab\there and trailing   ",
            "é中🙂 mixed",
        ] {
            for width in [13.0f32, 40.0, 400.0] {
                for (line, stops) in stops(text, width) {
                    let segments = stops.segments();
                    let mut display = line.content_display.start;
                    let mut x = stops.x_at(line.content_display.start);
                    assert_eq!(x, 0.0, "{text:?} {width}");
                    for segment in &segments {
                        if segment.display.start >= line.content_display.end {
                            break;
                        }
                        assert_eq!(segment.display.start, display, "{text:?} {width}");
                        assert_eq!(segment.x, x, "{text:?} {width}");
                        display = segment.display.end;
                        x += segment.advance;
                    }
                    assert_eq!(display, line.content_display.end, "{text:?} {width}");
                    assert_eq!(x, line.width, "{text:?} {width}");
                }
            }
        }
    }
}
