//! Text measurement.

use kern_core::WidgetKind;

/// Measures text for layout.
///
/// Advances are per `char`, in pixels. A char can occupy two UTF-16 display
/// units (an astral char); layout splits its advance so only the last unit
/// carries it, which keeps caret x monotone and never places a caret inside a
/// surrogate pair. A metrics implementation that shapes clusters (combining
/// marks, ZWJ sequences) returns the cluster advance on the last char of the
/// cluster and zero on the rest.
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
    /// advance is positive.
    fn tab_advance(&self, x: f32) -> f32 {
        let stop = 4.0 * self.advance(' ');
        if !stop.is_finite() || stop <= 0.0 {
            return 0.0;
        }
        stop - x.rem_euclid(stop)
    }

    /// A value that is equal exactly when two metrics measure identically.
    ///
    /// [`LayoutEngine::set_metrics`](crate::LayoutEngine::set_metrics) skips
    /// the full re-measure when the old and new fingerprints are equal, so an
    /// implementation may only return `Some` when equal fingerprints really
    /// promise the same advances, line height and ascent. The default `None`
    /// means "not comparable" and always re-measures.
    fn fingerprint(&self) -> Option<u64> {
        None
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
    /// `advance` calls, i.e. chars measured.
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

    fn fingerprint(&self) -> Option<u64> {
        // Not a measurement: the counter does not record it.
        self.inner.fingerprint()
    }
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
}
