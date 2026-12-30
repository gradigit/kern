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

use crate::bidi::Flow;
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
    /// Logical order advances toward the left in this cluster.
    pub rtl: bool,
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
    flow: Flow,
    stops: std::rc::Rc<Vec<LineStop>>,
}

impl Default for LineStops {
    fn default() -> Self {
        Self {
            flow: Flow::Plain,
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
            flow: self.flow,
            stops: std::rc::Rc::new(stops),
        }
    }

    pub fn is_bidirectional(&self) -> bool {
        self.flow != Flow::Plain
    }
    pub fn is_rtl(&self) -> bool {
        self.flow == Flow::Rtl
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
        // A display offset can have many source preimages (hidden runs).
        // Keep only the first and last in the resulting stop array. This
        // avoids a temporary list with two entries per atom.
        let first = atoms.partition_point(|a| a.display.start < line.display.start);
        let count = atoms[first..].partition_point(|a| a.display.start < line.display.end);
        let mut stops = Vec::with_capacity(count + 3);
        let mut pending = Boundary {
            first: line.source.start + source_base,
            last: line.source.start + source_base,
            display: line.display.start + display_base,
            x: 0.,
            height: 0.,
        };
        let mut x = 0.;
        for atom in &atoms[first..first + count] {
            pending.visit(
                &mut stops,
                atom.source.start + source_base,
                atom.display.start + display_base,
                x,
                atom.widget_height,
            );
            x += atom_advance(atom, x, metrics);
            pending.visit(
                &mut stops,
                atom.source.end + source_base,
                atom.display.end + display_base,
                x,
                atom.widget_height,
            );
        }
        // Even an empty hard line has a caret position before its break.
        if line.content_display.end >= line.display.start
            && line.content_display.end < line.display.end
        {
            pending.visit(
                &mut stops,
                line.content_source.end + source_base,
                line.content_display.end + display_base,
                x,
                0.,
            );
        }
        pending.visit(
            &mut stops,
            line.source.end + source_base,
            line.display.end + display_base,
            x,
            0.,
        );
        pending.emit(&mut stops);
        let flow = atoms.first().map_or(Flow::Plain, |a| a.bidi.flow);
        if flow != Flow::Plain {
            stops = crate::bidi::position(
                stops,
                &atoms[first..first + count],
                flow,
                line.content_display.end + display_base,
            );
        }
        Self {
            flow,
            stops: std::rc::Rc::new(stops),
        }
    }

    /// Transfer a unique stop walk to an off-thread geometry snapshot.
    pub fn into_stops(self) -> Vec<LineStop> {
        std::rc::Rc::try_unwrap(self.stops).unwrap_or_else(|shared| shared.as_ref().clone())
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
            Some(stop) if stop.display == display => {
                if affinity == Affinity::After && stop.affinity == StopAffinity::Before {
                    self.stops[next + 1].x
                } else {
                    stop.x
                }
            }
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

    /// Choose an edge of the actual cluster under the pointer. At a
    /// direction change, multiple logical stops may share one screen x.
    pub fn hit_cluster(stops: &[LineStop], x: f32) -> Option<LineStop> {
        let mut best = None;
        let mut distance = f32::INFINITY;
        for pair in stops.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            if a.display == b.display || a.x == b.x {
                continue;
            }
            let d = (a.x.min(b.x) - x).max(x - a.x.max(b.x)).max(0.);
            if d < distance {
                best = Some(if (x - a.x).abs() <= (x - b.x).abs() {
                    a
                } else {
                    b
                });
                if d == 0. {
                    break;
                }
                distance = d;
            }
        }
        best
    }

    /// Display offset of the stop nearest to `x`.
    ///
    /// Ties go to the earlier stop for `Before` and the later one for `After`.
    pub fn nearest_display(&self, x: f32, affinity: Affinity) -> Option<usize> {
        if self.is_bidirectional() {
            if let Some(stop) = Self::hit_cluster(self.stops(), x) {
                return Some(stop.display);
            }
        }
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

    /// Visual rectangles occupied by a logical range in mixed text. Each
    /// returned interval is relative to the line's left edge.
    pub fn display_spans(&self, display: Range<usize>) -> Vec<Range<f32>> {
        Self::spans(self.stops(), display, |s| s.display)
    }

    /// As above for source bytes. Accept a snapshot so accessibility can
    /// share the same geometry without retaining live layout state.
    pub fn source_spans(stops: &[LineStop], source: Range<usize>) -> Vec<Range<f32>> {
        Self::spans(stops, source, |s| s.source)
    }

    fn spans(
        stops: &[LineStop],
        range: Range<usize>,
        offset: impl Fn(&LineStop) -> usize,
    ) -> Vec<Range<f32>> {
        let mut result: Vec<Range<f32>> = Vec::new();
        if range.is_empty() {
            return result;
        }
        let start = stops
            .partition_point(|s| offset(s) <= range.start)
            .saturating_sub(1);
        for pair in stops[start..].windows(2) {
            let (a, b) = (&pair[0], &pair[1]);
            if offset(a) >= range.end {
                break;
            }
            if a.display == b.display || a.x == b.x {
                continue;
            }
            let x = a.x.min(b.x)..a.x.max(b.x);
            if let Some(last) = result.last_mut() {
                if last.end == x.start {
                    last.end = x.end;
                    continue;
                }
                if last.start == x.end {
                    last.start = x.start;
                    continue;
                }
            }
            result.push(x);
        }
        result.sort_unstable_by(|a, b| a.start.total_cmp(&b.start));
        result.dedup_by(|curr, prev| {
            if prev.end == curr.start {
                prev.end = curr.end;
                true
            } else {
                false
            }
        });
        result
    }

    /// Every drawable segment between consecutive stops, in display order.
    ///
    /// Groups of stops sharing one display offset collapse to their two edges
    /// (see [`LineSegment`]); the segment ending at the line break has zero
    /// advance and the break's source range. A widget segment carries the
    /// height the layout reserved for it.
    pub fn segments(&self) -> Vec<LineSegment> {
        self.segment_iter().collect()
    }

    /// The painted cluster containing a local x, including its leading
    /// pixel and excluding the next cluster's. A caret hit instead chooses
    /// the closer edge, which can belong to the next word.
    pub fn segment_at_x(&self, x: f32) -> Option<LineSegment> {
        if self.is_bidirectional() {
            return self
                .segment_iter()
                .find(|s| s.x <= x && x < s.x + s.advance);
        }
        // Equal positions include hidden Markdown and zero-advance runs.
        // The last such stop begins the next visible segment.
        let end = self.stops.partition_point(|s| s.x <= x);
        Self::segment(self.stops.get(end.checked_sub(1)?)?, self.stops.get(end)?)
    }

    /// Stream the same segments as [`Self::segments`] without allocating.
    /// Adjacent stops at a shared display offset describe hidden syntax.
    pub fn segment_iter(&self) -> impl DoubleEndedIterator<Item = LineSegment> + '_ {
        self.stops
            .windows(2)
            .filter_map(|pair| Self::segment(&pair[0], &pair[1]))
    }

    /// Consume one visible segment, leaving its end as the beginning
    /// of the next cluster. A paint client can then scan a run of stops
    /// directly without creating a segment for every individual glyph.
    #[inline]
    pub fn take_segment(rest: &mut &[LineStop]) -> Option<LineSegment> {
        while let [start, end, ..] = rest {
            let pair = Self::segment(start, end);
            *rest = &rest[1..];
            if pair.is_some() {
                return pair;
            }
        }
        None
    }

    #[inline]
    fn segment(start: &LineStop, end: &LineStop) -> Option<LineSegment> {
        (start.display != end.display).then_some(LineSegment {
            source: start.source..end.source,
            display: start.display..end.display,
            rtl: end.x < start.x,
            x: if end.x < start.x { end.x } else { start.x },
            advance: (end.x - start.x).abs(),
            widget_height: start.widget_height,
        })
    }
}

struct Boundary {
    first: usize,
    last: usize,
    display: usize,
    x: f32,
    height: f32,
}

impl Boundary {
    #[inline]
    fn visit(
        &mut self,
        stops: &mut Vec<LineStop>,
        source: usize,
        display: usize,
        x: f32,
        height: f32,
    ) {
        if self.display == display {
            debug_assert_eq!(self.x, x);
            self.last = source;
            self.height = self.height.max(height);
        } else {
            self.emit(stops);
            *self = Self {
                first: source,
                last: source,
                display,
                x,
                height: 0.0f32.max(height),
            };
        }
    }

    #[inline]
    fn emit(&self, stops: &mut Vec<LineStop>) {
        debug_assert!(self.first <= self.last);
        let stop = LineStop {
            source: self.first,
            display: self.display,
            x: self.x,
            affinity: StopAffinity::Both,
            widget_height: self.height,
        };
        if self.first == self.last {
            stops.push(stop);
        } else {
            stops.push(LineStop {
                affinity: StopAffinity::Before,
                ..stop
            });
            stops.push(LineStop {
                source: self.last,
                affinity: StopAffinity::After,
                ..stop
            });
        }
    }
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
    fn shared_boundaries_keep_both_affinities_and_the_tallest_widget() {
        // Multiple hidden ranges at one visual location, including both
        // sides of an image. Compare the streaming path with a group scan.
        for seed in 0..128 {
            let mut raw = vec![(83usize, 11usize, 0., 0.)];
            let mut steps = seed * 311 + 5;
            for offset in 1..=128 {
                steps = (steps * 43 + 3) % 107;
                let (source, display, x, _) = raw[raw.len() - 1];
                let visible = usize::from(steps % 4 != 0);
                let height = if steps % 9 == 0 { steps as f32 } else { 0. };
                raw.push((source, display, x, height));
                raw.push((83 + offset, display + visible, x + visible as f32, height));
            }
            let mut pending = Boundary {
                first: 83,
                last: 83,
                display: 11,
                x: 0.,
                height: 0.,
            };
            let mut actual = Vec::new();
            for &(source, display, x, h) in &raw {
                pending.visit(&mut actual, source, display, x, h);
            }
            pending.emit(&mut actual);
            let mut expected = Vec::new();
            let mut rest = raw.as_slice();
            while !rest.is_empty() {
                let n = rest.iter().take_while(|entry| entry.1 == rest[0].1).count();
                let group = &rest[..n];
                rest = &rest[n..];
                let (source, display, x, _) = group[0];
                let end = group[group.len() - 1].0;
                let widget_height = group.iter().map(|p| p.3).fold(0.0f32, f32::max);
                let first = LineStop {
                    source,
                    display,
                    x,
                    widget_height,
                    affinity: if source == end {
                        StopAffinity::Both
                    } else {
                        StopAffinity::Before
                    },
                };
                expected.push(first);
                if source != end {
                    expected.push(LineStop {
                        source: end,
                        affinity: StopAffinity::After,
                        ..first
                    });
                }
            }
            assert_eq!(actual, expected);
            let walk = LineStops {
                flow: Flow::Plain,
                stops: std::rc::Rc::new(actual),
            };
            let shared = walk.clone();
            assert_eq!(walk.into_stops(), expected);
            {
                let mut iter = shared.segment_iter();
                let mut remaining = shared.stops();
                for pair in expected.windows(2).filter(|p| p[0].display != p[1].display) {
                    let next = iter.next().unwrap();
                    assert_eq!(LineStops::take_segment(&mut remaining), Some(next.clone()));
                    assert_eq!(next.source, pair[0].source..pair[1].source);
                    assert_eq!(next.widget_height, pair[0].widget_height);
                }
                assert_eq!(iter.next(), None);
                assert_eq!(LineStops::take_segment(&mut remaining), None);
            }
            assert_eq!(shared.into_stops(), expected);
        }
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
    fn pointer_segments_match_the_painted_runs_at_both_edges() {
        for text in [
            "abc **xyz** _foo_ [link](u) ![img](p.png) end\nnext line",
            "한글🙂\tmore **bold**",
            "a שלום 42 עולם z",
            "**bold**",
            "",
        ] {
            for (_, row) in stops(text, 114.) {
                for x in (-1..=240).map(|n| n as f32 / 2.) {
                    assert_eq!(
                        row.segment_at_x(x),
                        row.segment_iter().find(|s| s.x <= x && x < s.x + s.advance),
                        "{text:?} x={x}",
                    );
                }
            }
        }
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
