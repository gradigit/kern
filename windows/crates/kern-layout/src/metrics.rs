//! Text measurement.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::ops::Range;
use std::rc::Rc;

use kern_core::{BlockKind, StyleSet, WidgetKind};

/// The style a text run is shaped in.
///
/// These are the metrics-relevant style axes: weight, slant, underline
/// decoration, code and formula faces, and heading size. Color,
/// strikethrough, link decoration and Markdown markers are paint, not
/// metrics, and are deliberately not here.
///
/// The type is `Copy + Hash` so it can be part of a cache key; the default
/// (all false) is [`REGULAR`](Self::REGULAR), the pre-style shaping input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct ShapeStyle {
    /// Bold weight.
    pub bold: bool,
    /// Italic slant.
    pub italic: bool,
    /// Underline decoration.
    pub underline: bool,
    /// Monospace (code) face.
    pub monospace: bool,
    /// Normalized formula. GDI uses a face with math glyph coverage.
    pub math: bool,
    /// Display equation typeset at the attachment size.
    pub math_panel: bool,
    /// Draw this resolved run right to left. The string stays in source order.
    pub rtl: bool,
    /// Markdown heading level for a scaled document face, or zero for body text.
    pub heading: u8,
}

impl ShapeStyle {
    /// No style: every flag false, the default.
    pub const REGULAR: Self = Self {
        bold: false,
        italic: false,
        underline: false,
        monospace: false,
        math: false,
        math_panel: false,
        rtl: false,
        heading: 0,
    };

    /// Bold weight.
    pub const BOLD: Self = Self {
        bold: true,
        ..Self::REGULAR
    };

    /// Italic slant.
    pub const ITALIC: Self = Self {
        italic: true,
        ..Self::REGULAR
    };

    /// Monospace (code) face.
    pub const MONOSPACE: Self = Self {
        monospace: true,
        ..Self::REGULAR
    };

    /// This style with the bold flag set to `bold`.
    pub fn with_bold(self, bold: bool) -> Self {
        Self { bold, ..self }
    }

    /// This style with the italic flag set to `italic`.
    pub fn with_italic(self, italic: bool) -> Self {
        Self { italic, ..self }
    }

    /// This style with the underline flag set to `underline`.
    pub fn with_underline(self, underline: bool) -> Self {
        Self { underline, ..self }
    }

    /// This style with the monospace flag set to `monospace`.
    pub fn with_monospace(self, monospace: bool) -> Self {
        Self { monospace, ..self }
    }

    /// The metrics style of an inline [`StyleSet`]: `STRONG` is bold,
    /// `EMPHASIS` italic, `CODE` monospace.
    ///
    /// `LINK`, `AUTOLINK`, `STRIKETHROUGH` and `MARKER` are paint, not metrics,
    /// and contribute nothing; no inline construct means underline.
    pub fn from_set(styles: StyleSet) -> Self {
        Self {
            bold: styles.contains(StyleSet::STRONG),
            // Math letters are italic like TeX math variables.
            italic: styles.contains(StyleSet::EMPHASIS) || styles.contains(StyleSet::MATH),
            underline: false,
            monospace: styles.contains(StyleSet::CODE),
            math: styles.contains(StyleSet::MATH),
            math_panel: styles.contains(StyleSet::MATH_PANEL),
            rtl: false,
            heading: 0,
        }
    }

    /// The base style of a block kind, applied under the inline styles:
    /// headings are bold, code blocks monospace, everything else regular.
    pub fn from_block(kind: BlockKind) -> Self {
        match kind {
            BlockKind::AtxHeading(_) | BlockKind::SetextHeading(_) => Self::BOLD,
            BlockKind::SourceLine
            | BlockKind::CodePage
            | BlockKind::FencedCode
            | BlockKind::IndentedCode => Self::MONOSPACE,
            _ => Self::REGULAR,
        }
    }

    /// Scale shared by text measurement, line geometry and DirectWrite paint.
    pub fn scale(self) -> f32 {
        if self.math_panel {
            return 23. / 16.;
        }
        match self.heading {
            1 => 1.75,
            2 => 1.4,
            3 => 1.2,
            4 => 1.1,
            _ => 1.0,
        }
    }

    /// The union of two styles: every flag set in either.
    pub fn union(self, other: Self) -> Self {
        Self {
            bold: self.bold || other.bold,
            italic: self.italic || other.italic,
            underline: self.underline || other.underline,
            monospace: self.monospace || other.monospace,
            math: self.math || other.math,
            math_panel: self.math_panel || other.math_panel,
            rtl: self.rtl || other.rtl,
            heading: self.heading.max(other.heading),
        }
    }
}

/// Size one inline widget occupies in the layout.
///
/// A widget is an inline object, not text: it has its own advance
/// ([`width`](Self::width)) and its own vertical extent
/// ([`height`](Self::height)). A widget taller than one line grows its line's
/// height, so the block height summary and hit testing stay exact.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WidgetSize {
    /// Horizontal advance in pixels.
    pub width: f32,
    /// Vertical extent in pixels.
    pub height: f32,
}

impl WidgetSize {
    /// A widget of `width` x `height` pixels.
    pub const fn new(width: f32, height: f32) -> Self {
        Self { width, height }
    }
}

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
/// A widget is an inline object, not text: its geometry comes from
/// [`widget_size`](TextMetrics::widget_size), never from the font's width for
/// the `U+FFFC` placeholder the display map uses for it.
///
/// A style is a shaping input only: [`line_height`](Self::line_height) and
/// [`ascent`](Self::ascent) are per layout, not per style - one line has one
/// height whatever faces its runs mix - and [`tab_advance`](Self::tab_advance)
/// measures the regular space. Styled vertical metrics are deferred until a
/// recorded golden shows a per-face delta.
pub trait TextMetrics {
    /// Number of source spaces inserted by an indentation command.
    fn indent_columns(&self) -> usize {
        4
    }

    /// Rich document geometry is opt-in so fixed-grid consumers and replay
    /// fixtures keep their exact advances and line boxes.
    fn document_layout(&self) -> bool {
        false
    }

    /// Horizontal space for list markers and the readable column.
    fn document_inset(&self, width: f32, readable: Option<f32>) -> f32 {
        let inset = crate::centered_inset(width, readable);
        if self.document_layout() && width.is_finite() && width > 0.0 {
            inset.max((self.line_height() * 2.2).min(width * 0.16))
        } else {
            inset
        }
    }

    /// Style used throughout wrapping, hit testing and painting.
    fn block_style(&self, kind: BlockKind) -> ShapeStyle {
        let mut style = ShapeStyle::from_block(kind);
        if self.document_layout() {
            if let BlockKind::AtxHeading(level) | BlockKind::SetextHeading(level) = kind {
                style.heading = level;
            }
        }
        style
    }

    /// Indent nested containers without exhausting a narrow wrap column.
    fn block_indent(&self, depth: usize, width: f32) -> f32 {
        if self.document_layout() {
            (depth as f32 * self.line_height() * 1.15).min(width.max(0.0) * 0.4)
        } else {
            0.0
        }
    }

    /// Apply the same line spacing in a fresh layout and an incremental one.
    fn line_geometry(
        &self,
        height: f32,
        style: ShapeStyle,
        first: bool,
        depth: usize,
    ) -> (f32, f32) {
        if !self.document_layout() {
            return (height, self.ascent());
        }
        let em = self.line_height();
        if height > em {
            // Diagrams and images own their cell, including their label baselines.
            return (height + em * 0.2, self.ascent());
        }
        let scale = style.scale();
        let space = if !first || depth > 0 {
            0.0
        } else if style.heading > 0 {
            0.8
        } else {
            0.4
        };
        let extra = em * space;
        let line = height.max(em * scale);
        let baseline = self.ascent() * scale + em * 0.09 + extra;
        (line + extra + em * 0.18, baseline)
    }

    /// Indented code has no opening fence line to hold its controls.
    /// Reserve the same band above the first row whether or not a
    /// control is visible. Continued pages never reserve a second one.
    fn block_line_geometry(
        &self,
        height: f32,
        kind: BlockKind,
        style: ShapeStyle,
        first: bool,
        depth: usize,
    ) -> (f32, f32) {
        let (height, baseline) = self.line_geometry(height, style, first, depth);
        if first && self.document_layout() && kind == BlockKind::IndentedCode {
            let band = self.indented_code_header_height();
            (height + band, baseline + band)
        } else {
            (height, baseline)
        }
    }

    /// Height of one regular document line including its leading.
    fn indented_code_header_height(&self) -> f32 {
        self.line_height() * 1.18
    }

    /// Advance in pixels of one char of text.
    fn advance(&self, ch: char) -> f32;

    /// Advance in pixels of one char of text in `style`.
    ///
    /// The style-aware counterpart of [`advance`](Self::advance): a backend
    /// whose bold, italic or code faces measure differently overrides this,
    /// and `advance` keeps meaning "the regular style". The default ignores
    /// the style and is exactly `advance`, so existing backends are
    /// unchanged. [`CachingMetrics`] keys its char cache by `(style, char)`.
    fn advance_styled(&self, ch: char, _style: ShapeStyle) -> f32 {
        self.advance(ch)
    }

    /// Advance in pixels of a widget (an inline object).
    fn widget_advance(&self, widget: &WidgetKind) -> f32;

    /// Size in pixels of a widget (an inline object).
    ///
    /// The single source of widget geometry for layout: wrapping uses
    /// [`width`](WidgetSize::width) and the line holding the widget reserves
    /// [`height`](WidgetSize::height) (a tall image makes its line tall, which
    /// grows the block and shifts every later line).
    ///
    /// A Mermaid diagram is not text and not a font glyph: its geometry comes
    /// from the deterministic layered layout (see
    /// [`layout_diagram`](crate::layout_diagram)), measured with this
    /// backend's advances. Every other widget uses the pre-height model: the
    /// advance from [`widget_advance`](Self::widget_advance) and exactly one
    /// line height. A backend that sizes widgets overrides this; layout never
    /// calls `widget_advance` itself.
    fn widget_size(&self, widget: &WidgetKind) -> WidgetSize {
        match widget {
            WidgetKind::Mermaid { diagram } => {
                crate::mermaid::layout_diagram(diagram, self, crate::mermaid::MAX_DIAGRAM_WIDTH)
                    .size()
            }
            _ => WidgetSize::new(self.widget_advance(widget), self.line_height()),
        }
    }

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
        let stop = 4.0 * self.advance_styled(' ', ShapeStyle::REGULAR);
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

    /// [`break_opportunities`](Self::break_opportunities) into a reusable
    /// buffer.
    ///
    /// The default delegates to the allocating hook and replaces `out` with
    /// its result, so existing backends keep working. A backend that fills
    /// `out` directly lets a wrapping pass reuse one buffer across every run
    /// instead of allocating a `Vec` per run.
    fn break_opportunities_into(&self, text: &str, out: &mut Vec<usize>) {
        out.clear();
        out.extend(self.break_opportunities(text));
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
            advance += self.advance_styled(ch, ShapeStyle::REGULAR);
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
    /// every advance and the total are finite and non-negative; the total is
    /// at least the cluster sum minus the last cluster's advance (layout puts
    /// the kerning residual on the last atom, and no atom may become
    /// negative); the method is pure (same input, same output) - hit testing
    /// caches it per display line. A result violating the contract is a bug:
    /// debug builds assert, release builds fall back to per-char clusters.
    ///
    /// The default shapes with [`cluster_starts`](Self::cluster_starts) as
    /// boundaries, sums per-char [`advance`](Self::advance) within each
    /// cluster, and takes the total from [`run_advance`](Self::run_advance).
    fn shape(&self, text: &str) -> ShapedRun {
        let starts = normalized_clusters(self.cluster_starts(text), text);
        let mut clusters = Vec::with_capacity(starts.len().saturating_sub(1));
        for pair in starts.windows(2) {
            let (start, end) = (pair[0], pair[1]);
            let advance = text[start..end].chars().fold(0.0f32, |x, ch| {
                x + self.advance_styled(ch, ShapeStyle::REGULAR)
            });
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

    /// Shape one visible text run in `style`.
    ///
    /// The style-aware counterpart of [`shape`](Self::shape): a backend that
    /// shapes bold, italic or code text differently overrides this, and
    /// `shape` keeps meaning "the regular style". The default ignores the
    /// style and is exactly `shape`, so every existing backend and every
    /// existing layout is unchanged (the A/B test proves it byte for byte).
    ///
    /// Contract: as [`shape`](Self::shape). [`CachingMetrics`] keys its run
    /// cache by `(style, text)`; a backend whose `shape` differs from its
    /// `shape_styled(.., ShapeStyle::REGULAR)` should make `shape` delegate to
    /// the regular style so a cached regular run never disagrees with a
    /// direct `shape` call.
    fn shape_styled(&self, text: &str, _style: ShapeStyle) -> ShapedRun {
        self.shape(text)
    }

    /// [`shape_styled`](Self::shape_styled) into a reusable cluster buffer,
    /// returning the run total.
    ///
    /// The default delegates to the allocating hook and replaces `out` with
    /// its clusters, so existing backends keep working unchanged. A backend
    /// that fills `out` directly avoids a `Vec<Cluster>` allocation per shaped
    /// run (layout reuses one scratch buffer across a whole document).
    fn shape_styled_into(&self, text: &str, style: ShapeStyle, out: &mut Vec<Cluster>) -> f32 {
        out.clear();
        let shaped = self.shape_styled(text, style);
        let advance = shaped.advance;
        out.extend(shaped.clusters);
        advance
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

    /// A copy of these metrics built after an external input changed, or
    /// `None` when nothing about them can change outside the value.
    ///
    /// [`fingerprint`](Self::fingerprint) lets
    /// [`LayoutEngine::set_metrics`](crate::LayoutEngine::set_metrics) skip a
    /// re-measure. A backend whose measurements depend on state outside itself
    /// (an image store's column or document directory) override this to return
    /// a value with a different fingerprint, so a caller holding a stale
    /// layout can force exactly one re-measure after that state changed.
    /// The default returns `None`: nothing to refresh.
    fn refreshed(&self) -> Option<Self>
    where
        Self: Sized,
    {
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

/// Whether `clusters` and `advance` satisfy the [`TextMetrics::shape`]
/// contract for `text` (see [`ShapedRun::is_valid_for`]).
pub(crate) fn shaped_is_valid(text: &str, clusters: &[Cluster], advance: f32) -> bool {
    let finite = |value: f32| value.is_finite() && value >= 0.0;
    if !finite(advance) {
        return false;
    }
    let mut offset = 0;
    for cluster in clusters {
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
    if offset != text.len() {
        return false;
    }
    // Layout adds the cluster advances left to right in f32: a sum that
    // overflows f32 would make its line width infinite even though the f64
    // residual check below is exact.
    let running = clusters
        .iter()
        .fold(0.0f32, |x, cluster| x + cluster.advance);
    if !running.is_finite() {
        return false;
    }
    if let Some(last) = clusters.last() {
        // f64: the cluster sum may overflow f32 while the difference that
        // matters is still exact.
        let sum: f64 = clusters.iter().map(|c| f64::from(c.advance)).sum();
        if f64::from(advance) < sum - f64::from(last.advance) {
            return false;
        }
    }
    true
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
    /// `text`: clusters tile it with non-empty char-boundary ranges, all
    /// advances and the total are finite and non-negative, the left-to-right
    /// f32 sum of the advances is finite (consumers add them up in f32), and
    /// the total does not undercut the last cluster - layout puts the whole
    /// kerning residual on the last atom, so a smaller total would give it a
    /// negative advance (non-monotone caret stops and a negative line width).
    pub fn is_valid_for(&self, text: &str) -> bool {
        shaped_is_valid(text, &self.clusters, self.advance)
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

    fn break_opportunities_into(&self, text: &str, out: &mut Vec<usize>) {
        out.clear();
        for (offset, ch) in text.char_indices() {
            if ch.is_whitespace() {
                out.push(offset + ch.len_utf8());
            }
        }
    }

    fn shape_styled_into(&self, text: &str, _style: ShapeStyle, out: &mut Vec<Cluster>) -> f32 {
        out.clear();
        out.reserve(text.len());
        let mut advance = 0.0f32;
        for (offset, ch) in text.char_indices() {
            let char_advance = self.advance(ch);
            advance += char_advance;
            out.push(Cluster {
                range: offset..offset + ch.len_utf8(),
                advance: char_advance,
            });
        }
        advance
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
    fn indent_columns(&self) -> usize {
        self.inner.indent_columns()
    }

    fn document_layout(&self) -> bool {
        self.inner.document_layout()
    }

    fn advance(&self, ch: char) -> f32 {
        self.advance_styled(ch, ShapeStyle::REGULAR)
    }

    fn advance_styled(&self, ch: char, style: ShapeStyle) -> f32 {
        self.record(|counts| counts.chars += 1);
        self.inner.advance_styled(ch, style)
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

    fn break_opportunities_into(&self, text: &str, out: &mut Vec<usize>) {
        self.inner.break_opportunities_into(text, out);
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
        self.shape_styled(text, ShapeStyle::REGULAR)
    }

    fn shape_styled(&self, text: &str, style: ShapeStyle) -> ShapedRun {
        // A shape measures its chars; count them once here (the inner shape's
        // own per-char calls are the inner metrics' business) so the work
        // accounting stays "chars measured", exactly like the pre-shaping
        // per-char path.
        let chars = text.chars().count() as u64;
        self.record(|counts| counts.chars += chars);
        self.inner.shape_styled(text, style)
    }

    fn shape_styled_into(&self, text: &str, style: ShapeStyle, out: &mut Vec<Cluster>) -> f32 {
        let chars = text.chars().count() as u64;
        self.record(|counts| counts.chars += chars);
        self.inner.shape_styled_into(text, style, out)
    }

    fn fingerprint(&self) -> Option<u64> {
        // Not a measurement: the counter does not record it.
        self.inner.fingerprint()
    }
}

/// Cache counters of a [`CachingMetrics`], in calls (never time).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CacheCounts {
    /// `advance` calls served from the per-char cache.
    pub advance_hits: u64,
    /// `advance` calls that reached the inner metrics.
    pub advance_misses: u64,
    /// `shape` calls served from the run cache.
    pub shape_hits: u64,
    /// `shape` calls that reached the inner metrics.
    pub shape_misses: u64,
}

impl CacheCounts {
    /// Total cache hits.
    pub fn hits(&self) -> u64 {
        self.advance_hits + self.shape_hits
    }

    /// Total cache misses (inner measurement calls).
    pub fn misses(&self) -> u64 {
        self.advance_misses + self.shape_misses
    }
}

/// Shared cache storage: clones of one [`CachingMetrics`] see the same entries
/// and counters.
struct CacheInner {
    /// Per-char advances, keyed by style and char.
    advances: RefCell<HashMap<(ShapeStyle, char), f32>>,
    /// Shaped runs, keyed by style and exact run text. The inner map borrows
    /// the text for lookups, so a hit allocates nothing; the text itself is
    /// one `Rc<str>` shared with the eviction queue, not a copy per cache.
    shapes: RefCell<HashMap<ShapeStyle, HashMap<std::rc::Rc<str>, ShapedRun>>>,
    /// Insertion order of the shaped keys, for FIFO eviction.
    order: RefCell<VecDeque<(ShapeStyle, std::rc::Rc<str>)>>,
    /// Maximum shaped runs kept; `0` disables the shaped cache.
    capacity: usize,
    counts: Cell<CacheCounts>,
}

impl CacheInner {
    /// Number of shaped runs cached across all styles.
    fn shaped_len(&self) -> usize {
        self.shapes.borrow().values().map(HashMap::len).sum()
    }
}

/// A [`TextMetrics`] wrapper that memoizes per-char advances and shaped runs.
///
/// The caches are keyed exactly - one entry per distinct `(style, char)` and
/// per distinct `(style, run text)` - so a hit returns a value identical to
/// what the inner metrics would compute; a 64-bit digest is never the key.
/// The style is part of the key because a run shaped bold is not a run shaped
/// regular: `shape` and `advance` are the regular style, and
/// `shape_styled`/`advance_styled` cache under the style they were given.
/// The shaped cache keeps at most
/// [`DEFAULT_SHAPE_CACHE`](Self::DEFAULT_SHAPE_CACHE) runs (oldest first out)
/// unless [`with_capacity`](Self::with_capacity) says otherwise, because a
/// long document has many distinct run texts - and every style of each.
///
/// Interior mutability (`Rc<RefCell<_>>`/`Rc<Cell<_>>`) keeps the `&self`
/// trait honest; the wrapper is `!Sync`, so use one instance per thread like
/// the layout engine. Clones share the caches and the counters.
///
/// # Soundness of a hit
///
/// A hit returns a value the inner metrics produced earlier, so the wrapped
/// metrics must be immutable for the life of the cache: `M` must not change
/// what it measures between calls (no interior mutability that does), and
/// clones of `M` must measure identically because clones of the wrapper share
/// the cache. `MockMetrics`, `GdiMetrics` and `ReplayMetrics` satisfy this;
/// a metrics whose measurement depends on mutable state must not be wrapped.
pub struct CachingMetrics<M> {
    inner: M,
    cache: Rc<CacheInner>,
}

impl<M> CachingMetrics<M> {
    /// Number of shaped runs kept by default.
    pub const DEFAULT_SHAPE_CACHE: usize = 4096;

    /// Wrap `inner` with a fresh cache of the default capacity.
    pub fn new(inner: M) -> Self {
        Self::with_capacity(inner, Self::DEFAULT_SHAPE_CACHE)
    }

    /// Wrap `inner`, keeping at most `capacity` shaped runs (`0` disables the
    /// shaped cache; per-char advances are still cached).
    pub fn with_capacity(inner: M, capacity: usize) -> Self {
        Self {
            inner,
            cache: Rc::new(CacheInner {
                advances: RefCell::new(HashMap::new()),
                shapes: RefCell::new(HashMap::new()),
                order: RefCell::new(VecDeque::new()),
                capacity,
                counts: Cell::new(CacheCounts::default()),
            }),
        }
    }

    /// The wrapped metrics.
    pub fn inner(&self) -> &M {
        &self.inner
    }

    /// A snapshot of the cache counters.
    pub fn counts(&self) -> CacheCounts {
        self.cache.counts.get()
    }

    /// Reset the cache counters to zero (the entries stay).
    pub fn reset_counts(&self) {
        self.cache.counts.set(CacheCounts::default());
    }

    /// Number of cached shaped runs.
    pub fn shaped_len(&self) -> usize {
        self.cache.shaped_len()
    }

    /// Number of cached per-char advances.
    pub fn advance_len(&self) -> usize {
        self.cache.advances.borrow().len()
    }

    /// Drop every cached entry (the counters stay).
    pub fn clear(&self) {
        self.cache.advances.borrow_mut().clear();
        self.cache.shapes.borrow_mut().clear();
        self.cache.order.borrow_mut().clear();
    }

    fn record(&self, update: impl FnOnce(&mut CacheCounts)) {
        let mut counts = self.cache.counts.get();
        update(&mut counts);
        self.cache.counts.set(counts);
    }
}

impl<M: Clone> Clone for CachingMetrics<M> {
    /// A clone shares the caches and counters with the original.
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
            cache: Rc::clone(&self.cache),
        }
    }
}

impl<M: std::fmt::Debug> std::fmt::Debug for CachingMetrics<M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CachingMetrics")
            .field("inner", &self.inner)
            .field("counts", &self.counts())
            .field("advances", &self.advance_len())
            .field("shapes", &self.shaped_len())
            .finish()
    }
}

impl<M: TextMetrics> TextMetrics for CachingMetrics<M> {
    fn indent_columns(&self) -> usize {
        self.inner.indent_columns()
    }

    fn document_layout(&self) -> bool {
        self.inner.document_layout()
    }

    fn advance(&self, ch: char) -> f32 {
        self.advance_styled(ch, ShapeStyle::REGULAR)
    }

    fn advance_styled(&self, ch: char, style: ShapeStyle) -> f32 {
        let key = (style, ch);
        if let Some(&advance) = self.cache.advances.borrow().get(&key) {
            self.record(|counts| counts.advance_hits += 1);
            return advance;
        }
        self.record(|counts| counts.advance_misses += 1);
        let advance = self.inner.advance_styled(ch, style);
        self.cache.advances.borrow_mut().insert(key, advance);
        advance
    }

    fn widget_advance(&self, widget: &WidgetKind) -> f32 {
        // Not cached: a widget's kind is not a cheap hash key and a document
        // has few distinct widgets.
        self.inner.widget_advance(widget)
    }

    fn line_height(&self) -> f32 {
        self.inner.line_height()
    }

    fn ascent(&self) -> f32 {
        self.inner.ascent()
    }

    fn tab_advance(&self, x: f32) -> f32 {
        // Position-dependent: the key would be the pen x.
        self.inner.tab_advance(x)
    }

    fn break_opportunities(&self, text: &str) -> Vec<usize> {
        self.inner.break_opportunities(text)
    }

    fn break_opportunities_into(&self, text: &str, out: &mut Vec<usize>) {
        self.inner.break_opportunities_into(text, out);
    }

    fn run_advance(&self, text: &str) -> f32 {
        self.inner.run_advance(text)
    }

    fn cluster_starts(&self, text: &str) -> Vec<usize> {
        self.inner.cluster_starts(text)
    }

    fn shape(&self, text: &str) -> ShapedRun {
        self.shape_styled(text, ShapeStyle::REGULAR)
    }

    fn shape_styled(&self, text: &str, style: ShapeStyle) -> ShapedRun {
        if let Some(run) = self
            .cache
            .shapes
            .borrow()
            .get(&style)
            .and_then(|runs| runs.get(text))
        {
            self.record(|counts| counts.shape_hits += 1);
            return run.clone();
        }
        self.record(|counts| counts.shape_misses += 1);
        let run = self.inner.shape_styled(text, style);
        if self.cache.capacity > 0 {
            let mut shapes = self.cache.shapes.borrow_mut();
            let mut order = self.cache.order.borrow_mut();
            if order.len() >= self.cache.capacity {
                if let Some((oldest_style, oldest_text)) = order.pop_front() {
                    if let Some(runs) = shapes.get_mut(&oldest_style) {
                        runs.remove(&*oldest_text);
                    }
                }
            }
            // One allocation for the text, shared by the map key and the
            // eviction queue.
            let key: std::rc::Rc<str> = std::rc::Rc::from(text);
            shapes
                .entry(style)
                .or_default()
                .insert(std::rc::Rc::clone(&key), run.clone());
            order.push_back((style, key));
        }
        run
    }

    fn shape_styled_into(&self, text: &str, style: ShapeStyle, out: &mut Vec<Cluster>) -> f32 {
        if let Some(run) = self
            .cache
            .shapes
            .borrow()
            .get(&style)
            .and_then(|runs| runs.get(text))
        {
            self.record(|counts| counts.shape_hits += 1);
            out.clear();
            out.extend_from_slice(&run.clusters);
            return run.advance;
        }
        self.record(|counts| counts.shape_misses += 1);
        let advance = self.inner.shape_styled_into(text, style, out);
        if self.cache.capacity > 0 {
            let run = ShapedRun {
                clusters: out.clone(),
                advance,
            };
            let mut shapes = self.cache.shapes.borrow_mut();
            let mut order = self.cache.order.borrow_mut();
            if order.len() >= self.cache.capacity {
                if let Some((oldest_style, oldest_text)) = order.pop_front() {
                    if let Some(runs) = shapes.get_mut(&oldest_style) {
                        runs.remove(&*oldest_text);
                    }
                }
            }
            let key: std::rc::Rc<str> = std::rc::Rc::from(text);
            shapes
                .entry(style)
                .or_default()
                .insert(std::rc::Rc::clone(&key), run);
            order.push_back((style, key));
        }
        advance
    }

    fn fingerprint(&self) -> Option<u64> {
        // Caching does not change what is measured: the wrapped metrics'
        // fingerprint stays exact.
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
    fn default_widget_size_is_the_widget_advance_by_one_line() {
        let metrics = MockMetrics::monospace();
        let size = metrics.widget_size(&image());
        assert_eq!(size.width, MockMetrics::WIDGET_ADVANCE);
        assert_eq!(size.height, MockMetrics::LINE_HEIGHT);
        // The default follows both hooks: a custom advance and a custom line
        // height.
        let custom = metrics.with_widget_advance(50.0).with_line_height(9.0);
        assert_eq!(custom.widget_size(&image()), WidgetSize::new(50.0, 9.0));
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
    fn a_residual_larger_than_the_last_cluster_is_invalid() {
        // A contract-legal-looking run whose total undercuts the last cluster
        // would give the last atom a negative advance (non-monotone stops, a
        // negative line width), so it is not a valid shaped run.
        let run = ShapedRun::from_clusters([(0..1, 8.0), (1..2, 8.0)]).with_advance(1.0);
        assert!(!run.is_valid_for("ab"), "{run:?}");
        // Exactly the last cluster's advance is the boundary: the last atom
        // becomes zero-width but never negative.
        let edge = ShapedRun::from_clusters([(0..1, 8.0), (1..2, 8.0)]).with_advance(8.0);
        assert!(edge.is_valid_for("ab"), "{edge:?}");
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

    #[test]
    fn caching_metrics_returns_identical_values() {
        for base in [MockMetrics::monospace(), MockMetrics::proportional()] {
            let cached = CachingMetrics::new(base);
            for text in ["", "a", "a b", "é中🙂", "x\u{0301}y"] {
                assert_eq!(cached.shape(text), base.shape(text), "{text:?}");
                for ch in text.chars() {
                    assert_eq!(cached.advance(ch).to_bits(), base.advance(ch).to_bits());
                }
            }
            assert_eq!(cached.line_height(), base.line_height());
            assert_eq!(cached.ascent(), base.ascent());
            assert_eq!(cached.fingerprint(), base.fingerprint());
        }
    }

    #[test]
    fn cached_queries_do_not_reach_the_inner_metrics() {
        let counted = CountingMetrics::new(MockMetrics::monospace());
        let cached = CachingMetrics::new(counted.clone());
        // First shape measures; the second is served from the cache.
        assert_eq!(cached.shape("ab"), cached.shape("ab"));
        let after_first = counted.counts().chars;
        assert!(after_first > 0, "the first shape measured");
        cached.shape("ab");
        assert_eq!(counted.counts().chars, after_first, "second shape is a hit");
        // Same for per-char advances.
        cached.advance('x');
        let after_char = counted.counts().chars;
        cached.advance('x');
        assert_eq!(counted.counts().chars, after_char, "second char is a hit");
        let counts = cached.counts();
        // Two shapes after the first ("ab" twice more) and one advance.
        assert_eq!(counts.shape_hits, 2);
        assert_eq!(counts.shape_misses, 1);
        assert_eq!(counts.advance_hits, 1);
        assert_eq!(counts.advance_misses, 1);
        assert_eq!(counts.hits(), 3);
        assert_eq!(counts.misses(), 2);
        cached.reset_counts();
        assert_eq!(cached.counts(), CacheCounts::default());
    }

    #[test]
    fn shape_cache_evicts_oldest_first() {
        let cached = CachingMetrics::with_capacity(MockMetrics::monospace(), 2);
        cached.shape("a");
        cached.shape("b");
        cached.shape("c");
        assert_eq!(cached.shaped_len(), 2);
        let counts = cached.counts();
        assert_eq!(counts.shape_misses, 3);
        // "a" was evicted, "c" is still cached.
        cached.shape("a");
        cached.shape("c");
        let counts_after = cached.counts();
        assert_eq!(counts_after.shape_misses, counts.shape_misses + 1);
        assert_eq!(counts_after.shape_hits, counts.shape_hits + 1);
        // Capacity 0 disables the shaped cache entirely.
        let uncached = CachingMetrics::with_capacity(MockMetrics::monospace(), 0);
        uncached.shape("a");
        uncached.shape("a");
        assert_eq!(uncached.shaped_len(), 0);
        assert_eq!(uncached.counts().shape_misses, 2);
    }

    #[test]
    fn a_second_layout_is_served_from_the_cache() {
        use kern_core::BlockIndex;

        use crate::layout::Layout;

        let counted = CountingMetrics::new(MockMetrics::monospace());
        let cached = CachingMetrics::new(counted.clone());
        let index = BlockIndex::new("alpha beta gamma\ndelta epsilon zeta");
        Layout::build_with_metrics(&index, 80.0, cached.clone());
        assert!(counted.counts().chars > 0, "the first layout measures");
        counted.reset();
        Layout::build_with_metrics(&index, 80.0, cached);
        assert_eq!(
            counted.counts().chars,
            0,
            "the second layout is shaped entirely from the cache"
        );
    }

    #[test]
    fn clones_share_the_cache_and_its_counters() {
        let cached = CachingMetrics::new(MockMetrics::monospace());
        let clone = cached.clone();
        clone.shape("ab");
        cached.shape("ab");
        assert_eq!(cached.counts().shape_hits, 1);
        assert_eq!(cached.shaped_len(), 1);
        assert_eq!(clone.counts(), cached.counts());
    }

    /// Every style the seam can carry, so a default that ignored one flag
    /// would show.
    const STYLES: [ShapeStyle; 8] = [
        ShapeStyle {
            math: true,
            math_panel: true,
            ..ShapeStyle::ITALIC
        },
        ShapeStyle::REGULAR,
        ShapeStyle::BOLD,
        ShapeStyle::ITALIC,
        ShapeStyle::MONOSPACE,
        ShapeStyle {
            math: true,
            ..ShapeStyle::ITALIC
        },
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

    #[test]
    fn shape_styled_defaults_to_shape() {
        for metrics in [MockMetrics::monospace(), MockMetrics::proportional()] {
            for style in STYLES {
                for text in ["", "a", "a b", "é中🙂", "x\u{0301}y", "tab\there"] {
                    let plain = metrics.shape(text);
                    let styled = metrics.shape_styled(text, style);
                    assert_eq!(styled, plain, "{style:?} {text:?}");
                    // Byte-identical, not just numerically equal: every
                    // cluster advance and the total compare bit for bit.
                    assert_eq!(styled.advance.to_bits(), plain.advance.to_bits());
                    for (a, b) in styled.clusters.iter().zip(&plain.clusters) {
                        assert_eq!(a.range, b.range);
                        assert_eq!(a.advance.to_bits(), b.advance.to_bits());
                    }
                }
            }
        }
    }

    #[test]
    fn advance_styled_defaults_to_advance() {
        for metrics in [MockMetrics::monospace(), MockMetrics::proportional()] {
            for style in STYLES {
                for ch in ['a', 'm', '中', '🙂', 'é', '\u{0301}', '\t'] {
                    assert_eq!(
                        metrics.advance_styled(ch, style).to_bits(),
                        metrics.advance(ch).to_bits(),
                        "{style:?} {ch:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn shape_cache_keys_include_the_style() {
        let counted = CountingMetrics::new(MockMetrics::monospace());
        let cached = CachingMetrics::new(counted.clone());
        // Emphasis and formulas are both italic but can use different faces.
        let styles = [
            ShapeStyle::REGULAR,
            ShapeStyle::BOLD,
            ShapeStyle::ITALIC,
            ShapeStyle::from_set(StyleSet::MATH),
        ];
        for _ in 0..2 {
            for style in styles {
                cached.shape_styled("ab", style);
            }
        }
        // `shape` is the regular style: it hits the first entry.
        cached.shape("ab");
        let counts = cached.counts();
        assert_eq!(counts.shape_misses, 4, "one miss per style");
        assert_eq!(counts.shape_hits, 5, "second call per style, plus shape");
        assert_eq!(cached.shaped_len(), 4);
        assert_eq!(counted.counts().chars, 4 * 2, "only misses measure");
        // The same style and text returns the same value as the inner one.
        assert_eq!(
            cached.shape_styled("ab", ShapeStyle::BOLD),
            counted.shape_styled("ab", ShapeStyle::BOLD)
        );
    }

    #[test]
    fn advance_cache_keys_include_the_style() {
        let counted = CountingMetrics::new(MockMetrics::monospace());
        let cached = CachingMetrics::new(counted.clone());
        cached.advance('x');
        cached.advance('x');
        for _ in 0..2 {
            cached.advance_styled('x', ShapeStyle::BOLD);
        }
        cached.advance_styled('x', ShapeStyle::ITALIC);
        let counts = cached.counts();
        assert_eq!(counts.advance_misses, 3, "one miss per style");
        assert_eq!(counts.advance_hits, 2);
        assert_eq!(cached.advance_len(), 3);
        assert_eq!(counted.counts().chars, 3, "only misses measure");
    }

    #[test]
    fn style_entries_share_the_shaped_cache_capacity() {
        // One slot across all styles: a new style evicts an old one.
        let cached = CachingMetrics::with_capacity(MockMetrics::monospace(), 1);
        cached.shape_styled("a", ShapeStyle::REGULAR);
        cached.shape_styled("a", ShapeStyle::BOLD);
        assert_eq!(cached.shaped_len(), 1);
        cached.shape_styled("a", ShapeStyle::REGULAR);
        let counts = cached.counts();
        assert_eq!(counts.shape_misses, 3, "the regular entry was evicted");
        assert_eq!(counts.shape_hits, 0);
    }

    /// A backend that shapes only through the styled hook: its `shape` is the
    /// plain default.
    struct StyledOnly(MockMetrics);

    impl TextMetrics for StyledOnly {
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

        fn shape_styled(&self, text: &str, style: ShapeStyle) -> ShapedRun {
            if style.bold {
                ShapedRun::single(text.len(), 1.0)
            } else {
                self.0.shape(text)
            }
        }
    }

    #[test]
    fn a_styled_only_backend_is_reached_through_the_cache() {
        // A cache miss must call `inner.shape_styled`, never `inner.shape`:
        // the bold override would otherwise be bypassed.
        let cached = CachingMetrics::new(StyledOnly(MockMetrics::monospace()));
        assert_eq!(cached.shape_styled("ab", ShapeStyle::BOLD).advance, 1.0);
        assert_eq!(
            cached.shape("ab").advance,
            16.0,
            "regular is the plain shape"
        );
        assert_eq!(cached.shape_styled("ab", ShapeStyle::BOLD).advance, 1.0);
        assert_eq!(cached.counts().shape_hits, 1);
    }

    #[test]
    fn shape_style_maps_styles_and_blocks() {
        assert_eq!(ShapeStyle::from_set(StyleSet::EMPTY), ShapeStyle::REGULAR);
        assert_eq!(ShapeStyle::from_set(StyleSet::STRONG), ShapeStyle::BOLD);
        assert_eq!(ShapeStyle::from_set(StyleSet::EMPHASIS), ShapeStyle::ITALIC);
        assert_eq!(ShapeStyle::from_set(StyleSet::CODE), ShapeStyle::MONOSPACE);
        let formula = ShapeStyle::from_set(StyleSet::MATH);
        assert!(formula.math && formula.italic);
        assert!(!ShapeStyle::from_set(StyleSet::EMPHASIS).math);
        assert!(ShapeStyle::BOLD.union(formula).math);
        assert!(formula.union(ShapeStyle::BOLD).math);
        assert_eq!(
            ShapeStyle::from_set(StyleSet::STRONG | StyleSet::EMPHASIS | StyleSet::CODE),
            ShapeStyle {
                bold: true,
                italic: true,
                monospace: true,
                ..ShapeStyle::REGULAR
            }
        );
        // Paint-only styles contribute nothing.
        for paint in [
            StyleSet::LINK,
            StyleSet::AUTOLINK,
            StyleSet::STRIKETHROUGH,
            StyleSet::MARKER,
        ] {
            assert_eq!(
                ShapeStyle::from_set(paint),
                ShapeStyle::REGULAR,
                "{paint:?}"
            );
        }
        // Block bases: headings bold, code blocks monospace, rest regular.
        assert_eq!(
            ShapeStyle::from_block(BlockKind::Paragraph),
            ShapeStyle::REGULAR
        );
        assert_eq!(
            ShapeStyle::from_block(BlockKind::AtxHeading(2)),
            ShapeStyle::BOLD
        );
        assert_eq!(
            ShapeStyle::from_block(BlockKind::SetextHeading(1)),
            ShapeStyle::BOLD
        );
        assert_eq!(
            ShapeStyle::from_block(BlockKind::FencedCode),
            ShapeStyle::MONOSPACE
        );
        assert_eq!(
            ShapeStyle::from_block(BlockKind::IndentedCode),
            ShapeStyle::MONOSPACE
        );
        // Union sets each flag of either side.
        let all = ShapeStyle::BOLD
            .union(ShapeStyle::ITALIC)
            .union(ShapeStyle::MONOSPACE);
        assert_eq!(
            all,
            ShapeStyle {
                bold: true,
                italic: true,
                monospace: true,
                ..ShapeStyle::REGULAR
            }
        );
        assert_eq!(all.union(ShapeStyle::REGULAR), all);
    }

    fn assert_into_hooks_match<M: TextMetrics>(metrics: &M) {
        let style = ShapeStyle::BOLD.union(ShapeStyle::MONOSPACE);
        let mut clusters = Vec::new();
        let mut breaks = Vec::new();
        for text in ["", "abc", "é中🙂 a\tb", "x\u{0301}y"] {
            clusters.clear();
            let total = metrics.shape_styled_into(text, style, &mut clusters);
            let allocating = metrics.shape_styled(text, style);
            assert_eq!(clusters, allocating.clusters, "{text:?}");
            assert_eq!(total.to_bits(), allocating.advance.to_bits(), "{text:?}");
            assert!(allocating.is_valid_for(text));

            // A stale buffer is cleared, not appended to.
            breaks.push(99);
            metrics.break_opportunities_into(text, &mut breaks);
            assert_eq!(breaks, metrics.break_opportunities(text), "{text:?}");
        }
    }

    #[test]
    fn into_hooks_match_the_allocating_hooks() {
        assert_into_hooks_match(&MockMetrics::monospace());
        assert_into_hooks_match(&MockMetrics::proportional());
        assert_into_hooks_match(&CachingMetrics::new(MockMetrics::monospace()));
    }

    #[test]
    fn the_default_folds_measure_through_advance_styled() {
        // A backend whose styled regular is not its plain advance: the
        // default shape/run_advance/tab_advance must not bypass the styled
        // hook. (Such a backend contradicts the documented "advance is the
        // regular style", but composition must still be closed.)
        struct StyledRegular(MockMetrics);

        impl TextMetrics for StyledRegular {
            fn advance(&self, ch: char) -> f32 {
                self.0.advance(ch)
            }

            fn advance_styled(&self, _ch: char, style: ShapeStyle) -> f32 {
                if style == ShapeStyle::REGULAR {
                    2.0
                } else {
                    1.0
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
        }

        let metrics = StyledRegular(MockMetrics::monospace());
        assert_eq!(metrics.advance('a'), 8.0, "the plain hook is untouched");
        assert_eq!(
            metrics.shape("ab").advance,
            4.0,
            "shape folds styled regular"
        );
        assert_eq!(metrics.run_advance("ab"), 4.0);
        assert_eq!(metrics.tab_advance(0.0), 8.0, "stop = 4 * styled space");
    }
}
