//! Fallback font families: per-codepoint family selection over per-family
//! metrics.
//!
//! A shaping backend that falls back per script - Latin from the UI font, CJK
//! from a CJK face, emoji from a color-emoji face - measures each char with
//! the metrics of the family that owns it. [`FallbackMetrics`] is that
//! composition: a [`FamilyTable`] maps codepoints to a [`Family`] and every
//! family delegates to its own [`TextMetrics`].
//!
//! The table is data, not a font: it is the deterministic classification a
//! backend's fallback chain is checked against, and a host-free test double
//! can prove the delegation on this machine. The real per-family metrics
//! (DirectWrite font faces) plug in on Windows.

use std::ops::RangeInclusive;

use kern_core::WidgetKind;

use crate::metrics::{Cluster, ShapeStyle, ShapedRun, TextMetrics};

/// Codepoint ranges the default table classifies as CJK.
const CJK_RANGES: &[(u32, u32)] = &[
    (0x1100, 0x115F),   // Hangul Jamo
    (0x2E80, 0x9FFF),   // CJK radicals .. CJK unified ideographs
    (0xAC00, 0xD7A3),   // Hangul syllables
    (0xF900, 0xFAFF),   // CJK compatibility ideographs
    (0xFE30, 0xFE4F),   // CJK compatibility forms
    (0xFF00, 0xFF60),   // Fullwidth forms
    (0xFFE0, 0xFFE6),   // Fullwidth signs
    (0x20000, 0x3FFFD), // CJK extension planes
];

/// Codepoint ranges the default table classifies as emoji.
const EMOJI_RANGES: &[(u32, u32)] = &[
    (0x2600, 0x27BF),   // Miscellaneous symbols and dingbats
    (0x1F000, 0x1FAFF), // Emoji and pictographs
];

/// The font family a codepoint falls back to.
///
/// These are abstract oracle classes, not DirectWrite family names: a real
/// backend's fallback family (e.g. `"Segoe UI Emoji"`) is mapped to one of
/// them for comparison, which is why a recorded fixture family name is
/// validated against this set rather than stored verbatim.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Family {
    /// The primary/UI face: the default for anything not classified
    /// otherwise, including scripts without their own fallback (Hebrew and
    /// Arabic measure with the UI font in most configurations).
    Latin,
    /// A CJK face.
    Cjk,
    /// A color-emoji face.
    Emoji,
}

impl Family {
    /// Every family, in a stable order (for folds and test matrices).
    pub const ALL: [Family; 3] = [Family::Latin, Family::Cjk, Family::Emoji];

    /// The stable name used by fixtures and diagnostics.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Latin => "latin",
            Self::Cjk => "cjk",
            Self::Emoji => "emoji",
        }
    }

    /// The family named `name`, if any.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|family| family.name() == name)
    }

    /// The default classification of `ch` (the same one
    /// [`FamilyTable::default`] encodes).
    pub fn for_char(ch: char) -> Self {
        let code = ch as u32;
        if CJK_RANGES
            .iter()
            .any(|&(start, end)| (start..=end).contains(&code))
        {
            Self::Cjk
        } else if EMOJI_RANGES
            .iter()
            .any(|&(start, end)| (start..=end).contains(&code))
        {
            Self::Emoji
        } else {
            Self::Latin
        }
    }
}

/// Why a [`FamilyTable`] is not usable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FamilyTableError {
    /// A range is empty (`start > end`).
    EmptyRange {
        /// Range start.
        start: u32,
        /// Range end (inclusive).
        end: u32,
    },
    /// Two ranges overlap.
    Overlap {
        /// Start of the later range.
        start: u32,
        /// End of the earlier range.
        end: u32,
    },
    /// A range extends past `char::MAX`.
    PastCharMax {
        /// Range start.
        start: u32,
        /// Range end (inclusive).
        end: u32,
    },
}

impl std::fmt::Display for FamilyTableError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EmptyRange { start, end } => {
                write!(f, "empty family range {start:#X}..={end:#X}")
            }
            Self::Overlap { start, end } => write!(
                f,
                "family range starting at {start:#X} overlaps the one ending at {end:#X}"
            ),
            Self::PastCharMax { start, end } => write!(
                f,
                "family range {start:#X}..={end:#X} extends past char::MAX"
            ),
        }
    }
}

impl std::error::Error for FamilyTableError {}

/// Sorted, non-overlapping codepoint ranges mapped to a family.
///
/// Unmatched codepoints are [`Family::Latin`]. [`Default`] is the standard
/// classification ([`Family::for_char`]): CJK and emoji ranges, Latin for
/// everything else. Hand-built tables should pass [`validate`](Self::validate)
/// before use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FamilyTable {
    /// `(start, end inclusive, family)`, sorted by start.
    ranges: Vec<(u32, u32, Family)>,
}

impl Default for FamilyTable {
    fn default() -> Self {
        let mut table = Self { ranges: Vec::new() };
        for &(start, end) in CJK_RANGES {
            table = table.with_range(start..=end, Family::Cjk);
        }
        for &(start, end) in EMOJI_RANGES {
            table = table.with_range(start..=end, Family::Emoji);
        }
        table
    }
}

impl FamilyTable {
    /// The default table (see [`Default`]).
    pub fn new() -> Self {
        Self::default()
    }

    /// An empty table: every char is Latin.
    pub fn empty() -> Self {
        Self { ranges: Vec::new() }
    }

    /// This table with `range` mapped to `family` (sorted on insert; overlap
    /// is reported by [`validate`](Self::validate), not prevented here).
    pub fn with_range(mut self, range: RangeInclusive<u32>, family: Family) -> Self {
        self.ranges.push((*range.start(), *range.end(), family));
        self.ranges.sort_by_key(|entry| entry.0);
        self
    }

    /// The family of `ch`: the range containing it, Latin when none does.
    ///
    /// With overlapping ranges (an unvalidated table) the range with the
    /// latest start that contains the char wins; [`validate`](Self::validate)
    /// rejects overlaps, so for a checked table the first candidate decides.
    pub fn family(&self, ch: char) -> Family {
        let code = ch as u32;
        let position = self.ranges.partition_point(|entry| entry.0 <= code);
        // Scan back over every range that starts at or before the char: with
        // overlaps an earlier range can still contain it.
        for &(_, end, family) in self.ranges[..position].iter().rev() {
            if code <= end {
                return family;
            }
        }
        Family::Latin
    }

    /// The mapped codepoint of every range, in order.
    pub fn entries(&self) -> impl Iterator<Item = (u32, u32, Family)> + '_ {
        self.ranges.iter().copied()
    }

    /// Number of mapped ranges.
    pub fn len(&self) -> usize {
        self.ranges.len()
    }

    /// Whether the table has no mapped ranges (every char is Latin).
    pub fn is_empty(&self) -> bool {
        self.ranges.is_empty()
    }

    /// Whether every range is non-empty, within `char::MAX`, sorted and
    /// non-overlapping.
    pub fn validate(&self) -> Result<(), FamilyTableError> {
        let mut previous_end: Option<u32> = None;
        for &(start, end, _) in &self.ranges {
            if start > end {
                return Err(FamilyTableError::EmptyRange { start, end });
            }
            if end > char::MAX as u32 {
                return Err(FamilyTableError::PastCharMax { start, end });
            }
            if let Some(previous_end) = previous_end {
                if start <= previous_end {
                    return Err(FamilyTableError::Overlap {
                        start,
                        end: previous_end,
                    });
                }
            }
            previous_end = Some(end);
        }
        Ok(())
    }
}

/// A [`TextMetrics`] that measures each char with the metrics of its
/// fallback family.
///
/// The family of a char comes from a [`FamilyTable`]; the metrics of a family
/// is the one given to [`with_family`](Self::with_family), or the primary
/// metrics when a family has none. Vertical metrics and widget advances are
/// the primary's: one line has one height, whatever families it mixes.
/// Shaped runs are split at family boundaries and each piece is shaped by its
/// own family's metrics, so a CJK face's clusters never leak into a Latin
/// run.
#[derive(Debug, Clone)]
pub struct FallbackMetrics<M> {
    primary: M,
    families: Vec<(Family, M)>,
    table: FamilyTable,
}

impl<M> FallbackMetrics<M> {
    /// `primary` metrics (Latin unless the table says otherwise) with the
    /// default table and no per-family overrides.
    pub fn new(primary: M) -> Self {
        Self {
            primary,
            families: Vec::new(),
            table: FamilyTable::default(),
        }
    }

    /// This metrics with `family` measured by `metrics` (later calls with the
    /// same family win).
    pub fn with_family(mut self, family: Family, metrics: M) -> Self {
        match self.families.iter_mut().find(|(known, _)| *known == family) {
            Some((_, existing)) => *existing = metrics,
            None => self.families.push((family, metrics)),
        }
        self
    }

    /// This metrics with a different family table.
    pub fn with_table(mut self, table: FamilyTable) -> Self {
        self.table = table;
        self
    }

    /// The family table in use.
    pub fn table(&self) -> &FamilyTable {
        &self.table
    }

    /// The family `ch` falls back to.
    pub fn family_for(&self, ch: char) -> Family {
        self.table.family(ch)
    }

    /// The metrics of `family`, if one was given.
    pub fn family_metrics(&self, family: Family) -> Option<&M> {
        self.families
            .iter()
            .find(|(known, _)| *known == family)
            .map(|(_, metrics)| metrics)
    }

    /// The metrics measuring `ch`: its family's, or the primary.
    pub fn metrics_for(&self, ch: char) -> &M {
        self.family_metrics(self.family_for(ch))
            .unwrap_or(&self.primary)
    }

    /// The primary metrics (vertical metrics, widgets).
    pub fn primary(&self) -> &M {
        &self.primary
    }

    /// Maximal one-family runs of `text` as `(byte range, family)`.
    pub fn family_segments(&self, text: &str) -> Vec<(std::ops::Range<usize>, Family)> {
        let mut segments: Vec<(std::ops::Range<usize>, Family)> = Vec::new();
        for (byte, ch) in text.char_indices() {
            let family = self.family_for(ch);
            match segments.last_mut() {
                Some((range, last)) if *last == family => range.end = byte + ch.len_utf8(),
                _ => segments.push((byte..byte + ch.len_utf8(), family)),
            }
        }
        segments
    }
}

impl<M: TextMetrics> TextMetrics for FallbackMetrics<M> {
    fn advance(&self, ch: char) -> f32 {
        self.metrics_for(ch).advance(ch)
    }

    fn advance_styled(&self, ch: char, style: ShapeStyle) -> f32 {
        self.metrics_for(ch).advance_styled(ch, style)
    }

    fn widget_advance(&self, widget: &WidgetKind) -> f32 {
        self.primary.widget_advance(widget)
    }

    fn line_height(&self) -> f32 {
        self.primary.line_height()
    }

    fn ascent(&self) -> f32 {
        self.primary.ascent()
    }

    fn tab_advance(&self, x: f32) -> f32 {
        // Tab stops are a line property: the primary's space advance.
        self.primary.tab_advance(x)
    }

    fn break_opportunities(&self, text: &str) -> Vec<usize> {
        let mut breaks = Vec::new();
        for (range, family) in self.family_segments(text) {
            let metrics = self.family_metrics(family).unwrap_or(&self.primary);
            breaks.extend(
                metrics
                    .break_opportunities(&text[range.clone()])
                    .into_iter()
                    .map(|offset| range.start + offset),
            );
        }
        breaks.sort_unstable();
        breaks.dedup();
        breaks
    }

    fn run_advance(&self, text: &str) -> f32 {
        self.family_segments(text)
            .into_iter()
            .map(|(range, family)| {
                let metrics = self.family_metrics(family).unwrap_or(&self.primary);
                metrics.run_advance(&text[range])
            })
            .fold(0.0f32, |x, advance| x + advance)
    }

    fn cluster_starts(&self, text: &str) -> Vec<usize> {
        let mut starts = vec![0];
        for (range, family) in self.family_segments(text) {
            let metrics = self.family_metrics(family).unwrap_or(&self.primary);
            starts.extend(
                metrics
                    .cluster_starts(&text[range.clone()])
                    .into_iter()
                    .map(|offset| range.start + offset),
            );
        }
        starts.push(text.len());
        starts.sort_unstable();
        starts.dedup();
        starts
    }

    fn shape(&self, text: &str) -> ShapedRun {
        self.shape_styled(text, ShapeStyle::REGULAR)
    }

    fn shape_styled(&self, text: &str, style: ShapeStyle) -> ShapedRun {
        let mut clusters = Vec::new();
        let mut advance = 0.0f32;
        for (range, family) in self.family_segments(text) {
            let metrics = self.family_metrics(family).unwrap_or(&self.primary);
            let piece = &text[range.clone()];
            let run = metrics.shape_styled(piece, style);
            if run.is_valid_for(piece) {
                let mut run = run;
                // Layout puts a run's kerning residual on its last atom.
                // Localize it here, onto this piece's last cluster: the piece's
                // residual belongs to the piece, not to the last atom of the
                // mixed-family run (a Latin kern must not shift a CJK atom or
                // the caret at the boundary).
                let sum: f64 = run
                    .clusters
                    .iter()
                    .map(|cluster| f64::from(cluster.advance))
                    .sum();
                let residual = f64::from(run.advance) - sum;
                if let Some(last) = run.clusters.last_mut() {
                    last.advance = (f64::from(last.advance) + residual).max(0.0) as f32;
                }
                clusters.extend(run.clusters.into_iter().map(|mut cluster| {
                    cluster.range =
                        range.start + cluster.range.start..range.start + cluster.range.end;
                    cluster
                }));
                advance += run.advance;
            } else {
                // A family metrics broke the shape contract: keep the layout
                // measurable with its per-char advances instead of panicking.
                debug_assert!(false, "invalid family shape for {piece:?}: {run:?}");
                for (offset, ch) in piece.char_indices() {
                    let width = metrics.advance_styled(ch, style);
                    clusters.push(Cluster {
                        range: range.start + offset..range.start + offset + ch.len_utf8(),
                        advance: width,
                    });
                    advance += width;
                }
            }
        }
        let run = ShapedRun { clusters, advance };
        if run.is_valid_for(text) {
            return run;
        }
        // f32 extremes: a family total can overflow the composite even when
        // every piece is valid. No multi-cluster run is valid then (consumers
        // add the clusters in f32), so collapse to one saturated cluster: the
        // line still measures and hit tests instead of panicking layout's
        // contract assert.
        if text.is_empty() {
            ShapedRun {
                clusters: Vec::new(),
                advance: 0.0,
            }
        } else {
            ShapedRun::single(text.len(), f32::MAX)
        }
    }

    fn fingerprint(&self) -> Option<u64> {
        // Equal fingerprints must promise equal measurement: the table (which
        // selects families) and every family metrics (which measures) are
        // folded; a metrics without a fingerprint makes the whole unknown.
        const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
        const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;
        let fold = |hash: u64, value: u64| {
            value.to_le_bytes().into_iter().fold(hash, |hash, byte| {
                (hash ^ u64::from(byte)).wrapping_mul(FNV_PRIME)
            })
        };
        let mut hash = FNV_OFFSET;
        for (start, end, family) in self.table.entries() {
            hash = fold(hash, u64::from(start));
            hash = fold(hash, u64::from(end));
            hash = fold(hash, family as u64);
        }
        hash = fold(hash, self.primary.fingerprint()?);
        for family in Family::ALL {
            match self.family_metrics(family) {
                Some(metrics) => {
                    hash = fold(hash, 1);
                    hash = fold(hash, metrics.fingerprint()?);
                }
                None => hash = fold(hash, 0),
            }
        }
        Some(hash)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A metrics double: one fixed advance and a break after every char.
    #[derive(Debug, Clone, Copy)]
    struct Fixed {
        advance: f32,
        line_height: f32,
    }

    impl Fixed {
        fn new(advance: f32) -> Self {
            Self {
                advance,
                line_height: 10.0,
            }
        }
    }

    impl TextMetrics for Fixed {
        fn advance(&self, _ch: char) -> f32 {
            self.advance
        }

        fn widget_advance(&self, _widget: &WidgetKind) -> f32 {
            0.0
        }

        fn line_height(&self) -> f32 {
            self.line_height
        }

        fn ascent(&self) -> f32 {
            self.line_height * 0.8
        }

        fn break_opportunities(&self, text: &str) -> Vec<usize> {
            text.char_indices().map(|(byte, _)| byte + 1).collect()
        }

        fn fingerprint(&self) -> Option<u64> {
            Some(u64::from(self.advance.to_bits()) << 32 | u64::from(self.line_height.to_bits()))
        }
    }

    fn fallback() -> FallbackMetrics<Fixed> {
        FallbackMetrics::new(Fixed::new(8.0))
            .with_family(Family::Cjk, Fixed::new(16.0))
            .with_family(Family::Emoji, Fixed::new(20.0))
    }

    #[test]
    fn the_default_table_classifies_scripts() {
        for ch in ['a', 'é', 'א', ' ', 'x'] {
            assert_eq!(Family::for_char(ch), Family::Latin, "{ch:?}");
        }
        for ch in ['中', 'あ', '한', 'Ａ'] {
            assert_eq!(Family::for_char(ch), Family::Cjk, "{ch:?}");
        }
        for ch in ['🙂', '☀', '🚀'] {
            assert_eq!(Family::for_char(ch), Family::Emoji, "{ch:?}");
        }
        // The table and the per-char helper agree everywhere they are defined.
        let table = FamilyTable::default();
        for code in [
            0x41u32, 0xE9, 0x5D0, 0x4E2D, 0x3042, 0xD55C, 0x1F642, 0x2600,
        ] {
            let ch = char::from_u32(code).unwrap();
            assert_eq!(table.family(ch), Family::for_char(ch), "{ch:?}");
        }
        assert_eq!(table.family(char::MAX), Family::Latin);
        assert!(table.validate().is_ok());
    }

    #[test]
    fn family_names_round_trip() {
        for family in Family::ALL {
            assert_eq!(Family::from_name(family.name()), Some(family));
        }
        assert_eq!(Family::from_name("symbol"), None);
    }

    #[test]
    fn advances_delegate_per_family() {
        let metrics = fallback();
        assert_eq!(metrics.advance('a'), 8.0);
        assert_eq!(metrics.advance('中'), 16.0);
        assert_eq!(metrics.advance('🙂'), 20.0);
        // A family without metrics uses the primary.
        let latin_only = FallbackMetrics::new(Fixed::new(8.0));
        assert_eq!(latin_only.advance('中'), 8.0);
        assert_eq!(latin_only.family_for('中'), Family::Cjk);
        // Vertical metrics are the primary's, whatever the family.
        assert_eq!(metrics.line_height(), 10.0);
        assert_eq!(metrics.ascent(), 8.0);
    }

    #[test]
    fn shaping_splits_at_family_boundaries() {
        let metrics = fallback();
        let text = "ab中🙂a";
        let run = metrics.shape(text);
        assert!(run.is_valid_for(text), "{run:?}");
        let expected: Vec<(std::ops::Range<usize>, f32)> = vec![
            (0..1, 8.0),
            (1..2, 8.0),
            (2..5, 16.0),
            (5..9, 20.0),
            (9..10, 8.0),
        ];
        assert_eq!(run.clusters.len(), expected.len());
        for (cluster, (range, advance)) in run.clusters.iter().zip(expected) {
            assert_eq!(cluster.range, range);
            assert_eq!(cluster.advance.to_bits(), advance.to_bits());
        }
        assert_eq!(run.advance, 8.0 + 8.0 + 16.0 + 20.0 + 8.0);
        // The segments are maximal one-family runs.
        let segments = metrics.family_segments(text);
        assert_eq!(
            segments,
            vec![
                (0..2, Family::Latin),
                (2..5, Family::Cjk),
                (5..9, Family::Emoji),
                (9..10, Family::Latin)
            ]
        );
        // Style flows through to every family metrics.
        assert_eq!(
            metrics.shape_styled(text, ShapeStyle::BOLD),
            metrics.shape(text),
            "the double ignores the style"
        );
    }

    #[test]
    fn breaks_and_starts_merge_across_segments() {
        let metrics = fallback();
        let text = "ab中";
        assert_eq!(metrics.break_opportunities(text), vec![1, 2, 3]);
        assert_eq!(metrics.cluster_starts(text), vec![0, 1, 2, 5]);
        assert_eq!(metrics.run_advance(text), 8.0 + 8.0 + 16.0);
    }

    #[test]
    fn a_custom_table_overrides_the_default() {
        let table = FamilyTable::empty().with_range('中' as u32..='中' as u32, Family::Latin);
        let metrics = fallback().with_table(table);
        assert_eq!(metrics.family_for('中'), Family::Latin);
        assert_eq!(metrics.advance('中'), 8.0);
        assert_eq!(
            metrics.family_for('🙂'),
            Family::Latin,
            "the empty table has no emoji"
        );
    }

    #[test]
    fn overlapping_ranges_consult_every_containing_range() {
        // The latest-start range does not contain 'p' (0x70), the earlier one
        // does: the documented "latest containing range wins" rule.
        let table = FamilyTable::empty()
            .with_range(0..=0x100, Family::Cjk)
            .with_range(0x40..=0x60, Family::Emoji);
        assert_eq!(table.family('p'), Family::Cjk);
        assert_eq!(table.family('A'), Family::Emoji, "the later range wins");
        assert_eq!(
            table.family('\u{101}'),
            Family::Latin,
            "outside every range"
        );
        // validate() names the overlap that makes the lookup ambiguous.
        assert!(matches!(
            table.validate(),
            Err(FamilyTableError::Overlap { .. })
        ));
    }

    #[test]
    fn tables_are_validated() {
        assert_eq!(FamilyTable::empty().validate(), Ok(()));
        // Runtime values: an empty range written literally is a clippy error.
        let (start, end) = (5u32, 4u32);
        assert_eq!(
            FamilyTable::empty()
                .with_range(start..=end, Family::Cjk)
                .validate(),
            Err(FamilyTableError::EmptyRange { start: 5, end: 4 })
        );
        assert_eq!(
            FamilyTable::empty()
                .with_range(0..=10, Family::Cjk)
                .with_range(5..=20, Family::Emoji)
                .validate(),
            Err(FamilyTableError::Overlap { start: 5, end: 10 })
        );
        assert_eq!(
            FamilyTable::empty()
                .with_range((char::MAX as u32)..=(char::MAX as u32) + 1, Family::Latin)
                .validate(),
            Err(FamilyTableError::PastCharMax {
                start: char::MAX as u32,
                end: char::MAX as u32 + 1
            })
        );
        // The default table is valid and its length is stable.
        assert_eq!(
            FamilyTable::default().len(),
            CJK_RANGES.len() + EMOJI_RANGES.len()
        );
        assert!(!FamilyTable::default().is_empty());
    }

    #[test]
    fn an_overflowing_composite_is_still_a_valid_run() {
        // Two family runs that are each valid but overflow f32 when summed:
        // the composite collapses to one saturated cluster instead of handing
        // layout an invalid run.
        #[derive(Clone, Copy)]
        struct Huge;

        impl TextMetrics for Huge {
            fn advance(&self, _ch: char) -> f32 {
                f32::MAX
            }
            fn widget_advance(&self, _widget: &WidgetKind) -> f32 {
                0.0
            }
            fn line_height(&self) -> f32 {
                10.0
            }
            fn ascent(&self) -> f32 {
                8.0
            }
        }

        let metrics = FallbackMetrics::new(Huge).with_family(Family::Cjk, Huge);
        let run = metrics.shape("a中");
        assert!(run.is_valid_for("a中"), "{run:?}");
        assert_eq!(run.clusters.len(), 1, "collapsed to a saturated cluster");
        assert_eq!(run.advance, f32::MAX);
        // A single family char still measures normally.
        assert!(metrics.shape("a").is_valid_for("a"));
    }

    #[test]
    fn fingerprints_distinguish_tables_and_families() {
        let a = fallback();
        let b = fallback();
        assert_eq!(a.fingerprint(), b.fingerprint());
        let different_family = FallbackMetrics::new(Fixed::new(8.0))
            .with_family(Family::Cjk, Fixed::new(17.0))
            .with_family(Family::Emoji, Fixed::new(20.0));
        assert_ne!(a.fingerprint(), different_family.fingerprint());
        let different_table = fallback().with_table(FamilyTable::empty());
        assert_ne!(a.fingerprint(), different_table.fingerprint());
        // A family metrics without a fingerprint makes the composition
        // unknown rather than lying.
        #[derive(Clone)]
        struct Opaque {
            inner: Fixed,
            fingerprint: Option<u64>,
        }
        impl TextMetrics for Opaque {
            fn advance(&self, ch: char) -> f32 {
                self.inner.advance(ch)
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
            fn fingerprint(&self) -> Option<u64> {
                self.fingerprint
            }
        }
        let exact = FallbackMetrics::new(Opaque {
            inner: Fixed::new(8.0),
            fingerprint: Some(1),
        })
        .with_family(
            Family::Cjk,
            Opaque {
                inner: Fixed::new(16.0),
                fingerprint: Some(2),
            },
        );
        assert!(exact.fingerprint().is_some());
        let opaque = exact.clone().with_family(
            Family::Cjk,
            Opaque {
                inner: Fixed::new(16.0),
                fingerprint: None,
            },
        );
        assert_eq!(opaque.fingerprint(), None);
    }
}
