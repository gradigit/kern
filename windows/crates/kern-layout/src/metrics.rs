//! Text measurement.

use std::ops::Range;

use kern_core::WidgetKind;

/// Measures text for layout.
///
/// Advances are per `char`, in pixels. A char can occupy two UTF-16 display
/// units (an astral char); layout splits its advance so only the last unit
/// carries it, which keeps caret x monotone and never places a caret inside a
/// surrogate pair.
///
/// A shaping backend overrides [`shape`](Self::shape), which measures a whole
/// visible run at once and returns its clusters (the units a caret may not
/// enter: combining sequences, ZWJ emoji, ligatures) with their advances and
/// the exact run total. Layout consumes that result - cluster advances for
/// wrapping and caret prefixes, the total for the run end - so cross-cluster
/// kerning is exact. The older hooks ([`cluster_starts`](Self::cluster_starts),
/// [`run_advance`](Self::run_advance), [`break_opportunities`]
/// (Self::break_opportunities)) stay as small, overridable pieces of the
/// default `shape`.
///
/// A widget is an inline object, not text: its advance comes from
/// [`widget_advance`](Self::widget_advance), never from the font's width for
/// the `U+FFFC` placeholder the display map uses for it.
pub trait TextMetrics {
    /// Advance in pixels of one char of text.
    fn advance(&self, ch: char) -> f32;

    /// Advance in pixels of a widget (an inline object).
    fn widget_advance(&self, widget: &WidgetKind) -> f32;

    /// Height in pixels of one line.
    fn line_height(&self) -> f32;

    /// Baseline distance in pixels from the top of the line.
    fn ascent(&self) -> f32;

    /// Advance of a tab whose left edge is at pen position `x` (relative to
    /// the visual line start).
    ///
    /// Tab stops are every four space advances; a tab at a stop advances a
    /// full stop. The default is deterministic for any metrics whose space
    /// advance is positive; a non-finite pen position advances a full stop.
    fn tab_advance(&self, x: f32) -> f32 {
        let stop = 4.0 * self.advance(' ');
        if !stop.is_finite() || stop <= 0.0 {
            return 0.0;
        }
        if !x.is_finite() {
            return stop;
        }
        stop - x.rem_euclid(stop)
    }

    /// Byte offsets in `text` after which a line may break, sorted.
    ///
    /// `text` is one visible text run (a display map text entry, hidden runs
    /// and widgets excluded), in UTF-8 bytes, so an offset is a position
    /// between two chars of the run. Layout breaks a wrapped line after the
    /// atom ending at an opportunity; an opportunity inside a cluster snaps
    /// to the cluster's end.
    ///
    /// An opportunity at `text.len()` is a break at the end of the run and is
    /// honored like any other: the last atom may hang past the width. Omit it
    /// when the run must not break at its end. The default is the pre-shaping
    /// rule: after every whitespace char.
    fn break_opportunities(&self, text: &str) -> Vec<usize> {
        whitespace_breaks(text)
    }

    /// Exact advance of `text` drawn as one run.
    ///
    /// The default sums per-char advances left to right - the pre-shaping
    /// measurement. [`shape`](Self::shape)'s default uses it for the run
    /// total, so a backend that only knows whole-run widths can override this
    /// alone.
    fn run_advance(&self, text: &str) -> f32 {
        let mut advance = 0.0f32;
        for ch in text.chars() {
            advance += self.advance(ch);
        }
        advance
    }

    /// Byte offsets in `text` where a cluster starts.
    ///
    /// A cluster is the smallest unit a caret may not enter: a base with its
    /// combining marks, a ZWJ emoji sequence, a ligature. Layout never splits a
    /// cluster across lines and caret stops exist only at cluster boundaries.
    /// `text` is one visible text run, as for
    /// [`break_opportunities`](Self::break_opportunities).
    ///
    /// Contract: offsets are byte offsets into `text`; `0` and `text.len()`
    /// are always implied and may be included; out-of-range, non-boundary,
    /// duplicate or unsorted offsets are normalized away by the default
    /// [`shape`](Self::shape). The default is every char boundary (no
    /// clustering).
    fn cluster_starts(&self, text: &str) -> Vec<usize> {
        default_clusters(text)
    }

    /// Shape one visible text run.
    ///
    /// Returns the run's clusters - byte ranges tiling `text`, in order, each
    /// with its exact advance - and the exact advance of the whole run. The
    /// two differ when shaping kerns or ligates across clusters: layout adds
    /// the difference to the last cluster's atom so the end of the run is
    /// exactly as wide as the shaper says, while caret x inside the run uses
    /// the cluster prefix. Tabs stay layout's business (their advance is
    /// position dependent) and are never part of a multi-char cluster.
    ///
    /// Contract: clusters tile `text` with non-empty, char-boundary ranges;
    /// every advance and the total are finite and non-negative; the method is
    /// pure (same input, same output) - hit testing caches it per display
    /// line. A result violating the contract is a bug: debug builds assert,
    /// release builds fall back to per-char clusters.
    ///
    /// The default shapes with [`cluster_starts`](Self::cluster_starts) as
    /// boundaries, sums per-char [`advance`](Self::advance) within each
    /// cluster, and takes the total from [`run_advance`](Self::run_advance).
    fn shape(&self, text: &str) -> ShapedRun {
        let starts = normalized_clusters(self.cluster_starts(text), text);
        let mut clusters = Vec::with_capacity(starts.len().saturating_sub(1));
        for pair in starts.windows(2) {
            let (start, end) = (pair[0], pair[1]);
            let advance = text[start..end]
                .chars()
                .fold(0.0f32, |x, ch| x + self.advance(ch));
            clusters.push(Cluster {
                range: start..end,
                advance,
            });
        }
        ShapedRun {
            clusters,
            advance: self.run_advance(text),
        }
    }

    /// A value that is equal exactly when two metrics measure identically.
    ///
    /// [`LayoutEngine::set_metrics`](crate::LayoutEngine::set_metrics) skips
    /// the full re-measure when the old and new fingerprints are equal, so an
    /// implementation may only return `Some` when equal fingerprints really
    /// promise the same advances, line height and ascent. The default `None`
    /// means "not comparable" and always re-measures; shaped metrics
    /// ([`shape`](Self::shape) overridden) return `None` unless they can fold
    /// every input of their shaping into the value.
    fn fingerprint(&self) -> Option<u64> {
        None
    }
}

/// One shaped cluster: a byte range of a text run and its exact advance.
#[derive(Debug, Clone, PartialEq)]
pub struct Cluster {
    /// Byte range of the cluster inside the run.
    pub range: Range<usize>,
    /// Exact advance of the cluster.
    pub advance: f32,
}

/// The shaped measurement of one text run, returned by
/// [`TextMetrics::shape`].
#[derive(Debug, Clone, PartialEq)]
pub struct ShapedRun {
    /// Clusters tiling the run, in order.
    pub clusters: Vec<Cluster>,
    /// Exact advance of the whole run. It differs from the sum of cluster
    /// advances when shaping kerns or ligates across cluster boundaries.
    pub advance: f32,
}

impl ShapedRun {
    /// One cluster covering `text_len` bytes at `advance`.
    pub fn single(text_len: usize, advance: f32) -> Self {
        Self {
            clusters: vec![Cluster {
                range: 0..text_len,
                advance,
            }],
            advance,
        }
    }

    /// From `(range, advance)` pairs; the total is their left-to-right sum.
    pub fn from_clusters(clusters: impl IntoIterator<Item = (Range<usize>, f32)>) -> Self {
        let clusters: Vec<Cluster> = clusters
            .into_iter()
            .map(|(range, advance)| Cluster { range, advance })
            .collect();
        let advance = clusters.iter().fold(0.0f32, |x, c| x + c.advance);
        Self { clusters, advance }
    }

    /// This run with an explicit total advance (kerning across clusters).
    pub fn with_advance(mut self, advance: f32) -> Self {
        self.advance = advance;
        self
    }

    /// Whether the run satisfies the [`TextMetrics::shape`] contract for
    /// `text`: clusters tile it with non-empty char-boundary ranges, and all
    /// advances and the total are finite and non-negative.
    pub fn is_valid_for(&self, text: &str) -> bool {
        let finite = |value: f32| value.is_finite() && value >= 0.0;
        if !finite(self.advance) {
            return false;
        }
        let mut offset = 0;
        for cluster in &self.clusters {
            if cluster.range.start != offset
                || cluster.range.end <= cluster.range.start
                || cluster.range.end > text.len()
                || !text.is_char_boundary(cluster.range.start)
                || !text.is_char_boundary(cluster.range.end)
                || !finite(cluster.advance)
            {
                return false;
            }
            offset = cluster.range.end;
        }
        offset == text.len()
    }

    /// Pen x at `offset` from cluster prefixes: advances of the clusters that
    /// end at or before it. An offset inside a cluster returns the cluster's
    /// start x (Before semantics).
    pub fn prefix_advance(&self, offset: usize) -> f32 {
        let mut x = 0.0f32;
        for cluster in &self.clusters {
            if cluster.range.end > offset {
                break;
            }
            x += cluster.advance;
        }
        x
    }
}

/// Which deterministic width table a [`MockMetrics`] uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MockFlavor {
    /// Every char advances [`MockMetrics::MONOSPACE_ADVANCE`].
    Monospace,
    /// Char classes get distinct advances: narrow punctuation 4, space 4,
    /// most text 8, wide letters 12, CJK/emoji 16, combining marks 0.
    Proportional,
}

/// Deterministic metrics for tests and headless layout.
///
/// The two flavours are fixed tables, not font approximations: the monospace
/// one makes every display unit cost the same, the proportional one
/// distinguishes every class the display map can produce (narrow, normal,
/// wide, CJK, astral, combining) so a test can tell them apart by x alone.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MockMetrics {
    flavor: MockFlavor,
    line_height: f32,
    ascent: f32,
    widget_advance: f32,
}

impl MockMetrics {
    /// Advance of every char in the monospace flavour.
    pub const MONOSPACE_ADVANCE: f32 = 8.0;
    /// Default line height of both flavours.
    pub const LINE_HEIGHT: f32 = 20.0;
    /// Default baseline distance of both flavours.
    pub const ASCENT: f32 = 15.0;
    /// Default widget advance of both flavours.
    pub const WIDGET_ADVANCE: f32 = 24.0;

    /// The monospace flavour: every char is [`MONOSPACE_ADVANCE`](Self::MONOSPACE_ADVANCE).
    pub fn monospace() -> Self {
        Self {
            flavor: MockFlavor::Monospace,
            line_height: Self::LINE_HEIGHT,
            ascent: Self::ASCENT,
            widget_advance: Self::WIDGET_ADVANCE,
        }
    }

    /// The proportional flavour (see [`MockFlavor::Proportional`]).
    pub fn proportional() -> Self {
        Self {
            flavor: MockFlavor::Proportional,
            ..Self::monospace()
        }
    }

    /// This metrics with a different line height (0.0 is legal and makes
    /// every line zero-height).
    pub fn with_line_height(mut self, line_height: f32) -> Self {
        self.line_height = line_height;
        self
    }

    /// This metrics with a different baseline distance.
    pub fn with_ascent(mut self, ascent: f32) -> Self {
        self.ascent = ascent;
        self
    }

    /// This metrics with a different widget advance.
    pub fn with_widget_advance(mut self, widget_advance: f32) -> Self {
        self.widget_advance = widget_advance;
        self
    }

    /// The flavour in use.
    pub fn flavor(&self) -> MockFlavor {
        self.flavor
    }
}

impl TextMetrics for MockMetrics {
    fn advance(&self, ch: char) -> f32 {
        if ch.is_control() {
            return 0.0;
        }
        match self.flavor {
            MockFlavor::Monospace => Self::MONOSPACE_ADVANCE,
            MockFlavor::Proportional => proportional_advance(ch),
        }
    }

    fn widget_advance(&self, _widget: &WidgetKind) -> f32 {
        // A real backend sizes an image widget from its intrinsic size; the
        // mock has one fixed advance for every widget.
        self.widget_advance
    }

    fn line_height(&self) -> f32 {
        self.line_height
    }

    fn ascent(&self) -> f32 {
        self.ascent
    }

    fn fingerprint(&self) -> Option<u64> {
        // Every field the two flavours measure from, hashed by bit pattern
        // (a false mismatch only costs one re-measure; a false match would
        // be wrong, so only exact fields are folded).
        let flavor = match self.flavor {
            MockFlavor::Monospace => 0u64,
            MockFlavor::Proportional => 1,
        };
        let mut hash = flavor;
        for bits in [self.line_height, self.ascent, self.widget_advance] {
            hash = hash
                .wrapping_mul(0x0000_0100_0000_01b3)
                .wrapping_add(u64::from(bits.to_bits()));
        }
        Some(hash)
    }
}

/// Deterministic advance table of [`MockFlavor::Proportional`].
fn proportional_advance(ch: char) -> f32 {
    if is_wide(ch) {
        return 16.0;
    }
    if is_combining(ch) {
        return 0.0;
    }
    match ch {
        ' ' => 4.0,
        'i' | 'l' | 'j' | 't' | 'f' | 'r' | '.' | ',' | ':' | ';' | '\'' | '!' | '|' => 4.0,
        'm' | 'w' | 'M' | 'W' => 12.0,
        _ => 8.0,
    }
}

/// Combining marks: zero advance in the proportional flavour.
fn is_combining(ch: char) -> bool {
    matches!(
        ch as u32,
        0x0300..=0x036F | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF | 0xFE20..=0xFE2F
    )
}

/// East-Asian-wide and emoji ranges: 16 px in the proportional flavour.
fn is_wide(ch: char) -> bool {
    matches!(
        ch as u32,
        0x1100..=0x115F
            | 0x2E80..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE30..=0xFE4F
            | 0xFF00..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x1F300..=0x1FAFF
            | 0x20000..=0x3FFFD
    )
}

/// Work counters of a [`CountingMetrics`], in calls (never time).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WorkCounts {
    /// Chars measured: through `advance` or through a shaping hook (`shape`
    /// counts one per char of the run it shapes, `run_advance` one per char).
    pub chars: u64,
    /// `widget_advance` calls.
    pub widgets: u64,
    /// `line_height` calls.
    pub line_heights: u64,
    /// `ascent` calls.
    pub ascents: u64,
    /// `tab_advance` calls.
    pub tab_advances: u64,
}

impl WorkCounts {
    /// Total measurement calls.
    pub fn total(&self) -> u64 {
        self.chars + self.widgets + self.line_heights + self.ascents + self.tab_advances
    }

    /// Add `other` to this counter.
    pub fn add(&mut self, other: WorkCounts) {
        self.chars += other.chars;
        self.widgets += other.widgets;
        self.line_heights += other.line_heights;
        self.ascents += other.ascents;
        self.tab_advances += other.tab_advances;
    }
}

/// A [`TextMetrics`] wrapper that counts every measurement call.
///
/// The counters are deterministic (calls, not time), so a test can prove that
/// an incremental sync measured only the dirty blocks: after one edit the
/// measured chars are bounded by the edited block's content, not the
/// document. Interior mutability (`Rc<Cell>`) keeps the `&self` trait honest;
/// the wrapper is single-threaded like the engine.
#[derive(Debug, Clone)]
pub struct CountingMetrics<M> {
    inner: M,
    counts: std::rc::Rc<std::cell::Cell<WorkCounts>>,
}

impl<M> CountingMetrics<M> {
    /// Wrap `inner` with a fresh counter.
    pub fn new(inner: M) -> Self {
        Self {
            inner,
            counts: std::rc::Rc::new(std::cell::Cell::new(WorkCounts::default())),
        }
    }

    /// The wrapped metrics.
    pub fn inner(&self) -> &M {
        &self.inner
    }

    /// A snapshot of the counters.
    pub fn counts(&self) -> WorkCounts {
        self.counts.get()
    }

    /// Reset the counters to zero.
    pub fn reset(&self) {
        self.counts.set(WorkCounts::default());
    }

    fn record(&self, update: impl FnOnce(&mut WorkCounts)) {
        let mut counts = self.counts.get();
        update(&mut counts);
        self.counts.set(counts);
    }
}

impl<M: TextMetrics> TextMetrics for CountingMetrics<M> {
    fn advance(&self, ch: char) -> f32 {
        self.record(|counts| counts.chars += 1);
        self.inner.advance(ch)
    }
    fn widget_advance(&self, widget: &WidgetKind) -> f32 {
        self.record(|counts| counts.widgets += 1);
        self.inner.widget_advance(widget)
    }

    fn line_height(&self) -> f32 {
        self.record(|counts| counts.line_heights += 1);
        self.inner.line_height()
    }

    fn ascent(&self) -> f32 {
        self.record(|counts| counts.ascents += 1);
        self.inner.ascent()
    }

    fn tab_advance(&self, x: f32) -> f32 {
        self.record(|counts| counts.tab_advances += 1);
        self.inner.tab_advance(x)
    }

    fn break_opportunities(&self, text: &str) -> Vec<usize> {
        // Line-break analysis, not a measurement: the counter does not
        // record it (the shaped hooks have no work fields).
        self.inner.break_opportunities(text)
    }

    fn run_advance(&self, text: &str) -> f32 {
        // A run measures its chars; count them as measured so the per-char
        // work accounting is unchanged from the pre-shaping path.
        let chars = text.chars().count() as u64;
        self.record(|counts| counts.chars += chars);
        self.inner.run_advance(text)
    }

    fn cluster_starts(&self, text: &str) -> Vec<usize> {
        self.inner.cluster_starts(text)
    }

    fn shape(&self, text: &str) -> ShapedRun {
        // A shape measures its chars; count them once here (the inner shape's
        // own per-char calls are the inner metrics' business) so the work
        // accounting stays "chars measured", exactly like the pre-shaping
        // per-char path.
        let chars = text.chars().count() as u64;
        self.record(|counts| counts.chars += chars);
        self.inner.shape(text)
    }

    fn fingerprint(&self) -> Option<u64> {
        // Not a measurement: the counter does not record it.
        self.inner.fingerprint()
    }
}

/// Default cluster starts: every char boundary, the end included.
fn default_clusters(text: &str) -> Vec<usize> {
    let mut starts: Vec<usize> = text.char_indices().map(|(offset, _)| offset).collect();
    starts.push(text.len());
    starts
}

/// `offsets` restricted to sorted char boundaries of `text` in `0..=len`,
/// with `0`, `len` and both sides of every tab included.
fn normalized_clusters(mut offsets: Vec<usize>, text: &str) -> Vec<usize> {
    offsets.retain(|&offset| offset <= text.len() && text.is_char_boundary(offset));
    offsets.push(0);
    offsets.push(text.len());
    for (offset, ch) in text.char_indices() {
        if ch == '\t' {
            offsets.push(offset);
            offsets.push(offset + 1);
        }
    }
    offsets.sort_unstable();
    offsets.dedup();
    offsets
}

/// Default break opportunities: after every whitespace char.
fn whitespace_breaks(text: &str) -> Vec<usize> {
    text.char_indices()
        .filter(|(_, ch)| ch.is_whitespace())
        .map(|(offset, ch)| offset + ch.len_utf8())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image() -> WidgetKind {
        WidgetKind::Image {
            destination: "i.png".to_string(),
            title: None,
            alt: "i".to_string(),
        }
    }

    #[test]
    fn monospace_advance_is_uniform() {
        let metrics = MockMetrics::monospace();
        for ch in ['a', 'm', '中', '🙂', 'é'] {
            assert_eq!(metrics.advance(ch), MockMetrics::MONOSPACE_ADVANCE, "{ch}");
        }
        assert_eq!(metrics.advance('\t'), 0.0, "tabs are layout's job");
        assert_eq!(metrics.advance('\n'), 0.0);
        assert_eq!(metrics.line_height(), MockMetrics::LINE_HEIGHT);
        assert_eq!(metrics.ascent(), MockMetrics::ASCENT);
    }

    #[test]
    fn proportional_distinguishes_classes() {
        let metrics = MockMetrics::proportional();
        assert_eq!(metrics.advance('i'), 4.0);
        assert_eq!(metrics.advance(' '), 4.0);
        assert_eq!(metrics.advance('a'), 8.0);
        assert_eq!(metrics.advance('m'), 12.0);
        assert_eq!(metrics.advance('中'), 16.0);
        assert_eq!(metrics.advance('🙂'), 16.0);
        assert_eq!(metrics.advance('\u{0301}'), 0.0);
        assert!(metrics.advance('i') < metrics.advance('a'));
        assert!(metrics.advance('a') < metrics.advance('m'));
    }

    #[test]
    fn widget_advance_is_not_the_font_width_of_the_placeholder() {
        let metrics = MockMetrics::monospace();
        assert_eq!(
            metrics.widget_advance(&image()),
            MockMetrics::WIDGET_ADVANCE
        );
        assert_ne!(
            metrics.widget_advance(&image()),
            metrics.advance('\u{FFFC}')
        );
        let wide = metrics.with_widget_advance(100.0);
        assert_eq!(wide.widget_advance(&image()), 100.0);
        assert_eq!(wide.advance('a'), MockMetrics::MONOSPACE_ADVANCE);
    }

    #[test]
    fn tab_advances_to_the_next_stop() {
        let mono = MockMetrics::monospace();
        // Stop = 4 * 8 = 32.
        assert_eq!(mono.tab_advance(0.0), 32.0);
        assert_eq!(mono.tab_advance(8.0), 24.0);
        assert_eq!(mono.tab_advance(31.0), 1.0);
        assert_eq!(mono.tab_advance(32.0), 32.0);
        let prop = MockMetrics::proportional();
        // Stop = 4 * 4 = 16.
        assert_eq!(prop.tab_advance(0.0), 16.0);
        assert_eq!(prop.tab_advance(8.0), 8.0);
        let zero = MockMetrics::monospace().with_line_height(0.0);
        assert_eq!(
            zero.tab_advance(0.0),
            32.0,
            "line height does not affect tabs"
        );
    }

    #[test]
    fn default_break_opportunities_match_the_whitespace_rule() {
        let metrics = MockMetrics::monospace();
        assert!(metrics.break_opportunities("").is_empty());
        assert!(metrics.break_opportunities("abc").is_empty());
        assert_eq!(metrics.break_opportunities("a b"), vec![2]);
        assert_eq!(metrics.break_opportunities("a\tb c"), vec![2, 4]);
        assert_eq!(metrics.break_opportunities("a\nb"), vec![2]);
        assert_eq!(metrics.break_opportunities("ab "), vec![3]);
        // U+3000 IDEOGRAPHIC SPACE is whitespace and three bytes long.
        assert_eq!(metrics.break_opportunities("a\u{3000}b"), vec![4]);
    }

    #[test]
    fn default_run_advance_is_the_sum_of_advances() {
        for metrics in [MockMetrics::monospace(), MockMetrics::proportional()] {
            for text in ["", "abc", "é中🙂", "a\tb", "x\u{0301}y"] {
                let expected = text.chars().fold(0.0f32, |x, ch| x + metrics.advance(ch));
                assert_eq!(
                    metrics.run_advance(text).to_bits(),
                    expected.to_bits(),
                    "{text:?}"
                );
            }
        }
    }

    #[test]
    fn default_cluster_starts_are_every_char_boundary() {
        let metrics = MockMetrics::monospace();
        assert_eq!(metrics.cluster_starts(""), vec![0]);
        assert_eq!(metrics.cluster_starts("ab"), vec![0, 1, 2]);
        assert_eq!(metrics.cluster_starts("é中🙂"), vec![0, 2, 5, 9]);
    }

    #[test]
    fn default_shape_is_one_cluster_per_char() {
        for metrics in [MockMetrics::monospace(), MockMetrics::proportional()] {
            for text in ["a", "a b", "é中🙂", "x\u{0301}y"] {
                let shaped = metrics.shape(text);
                let expected: Vec<Cluster> = text
                    .char_indices()
                    .map(|(offset, ch)| Cluster {
                        range: offset..offset + ch.len_utf8(),
                        advance: metrics.advance(ch),
                    })
                    .collect();
                assert_eq!(shaped.clusters, expected, "{text:?}");
                assert_eq!(
                    shaped.advance.to_bits(),
                    metrics.run_advance(text).to_bits(),
                    "{text:?}"
                );
                assert!(shaped.is_valid_for(text), "{text:?}");
            }
        }
    }

    #[test]
    fn shaped_run_helpers() {
        let run = ShapedRun::from_clusters([(0..2, 8.0), (2..4, 16.0)]);
        assert_eq!(run.advance, 24.0);
        assert!(run.is_valid_for("abab"));
        assert!(!run.is_valid_for("abc"), "clusters must tile the text");
        assert_eq!(run.prefix_advance(0), 0.0);
        assert_eq!(run.prefix_advance(1), 0.0, "inside the first cluster");
        assert_eq!(run.prefix_advance(2), 8.0);
        assert_eq!(run.prefix_advance(4), 24.0);
        assert_eq!(ShapedRun::single(3, 12.0).advance, 12.0);
        // Invalid runs are rejected: gap, non-boundary, NaN advance.
        for invalid in [
            ShapedRun::from_clusters([(0..1, 8.0), (2..3, 8.0)]),
            ShapedRun::from_clusters([(0..1, 8.0), (1..2, 8.0)]).with_advance(f32::NAN),
            ShapedRun::from_clusters([(0..1, -8.0)]),
        ] {
            assert!(!invalid.is_valid_for("ab"), "{invalid:?}");
        }
    }

    /// A mock whose cluster list is deliberately messy: unsorted, duplicated,
    /// out of range and non-boundary offsets.
    struct OddClusters(MockMetrics);

    impl TextMetrics for OddClusters {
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

        fn cluster_starts(&self, _text: &str) -> Vec<usize> {
            vec![2, 0, 1, 1, 99, 1]
        }
    }

    #[test]
    fn shape_normalizes_messy_cluster_lists() {
        // For "ab": only 0, 1 and 2 survive, sorted and deduplicated.
        let shaped = OddClusters(MockMetrics::monospace()).shape("ab");
        assert_eq!(
            shaped.clusters,
            vec![
                Cluster {
                    range: 0..1,
                    advance: 8.0
                },
                Cluster {
                    range: 1..2,
                    advance: 8.0
                },
            ]
        );
        assert!(shaped.is_valid_for("ab"));
    }
}
