//! Test-support replay of shaped metrics from a JSON fixture.
//!
//! Dev-only: this module is compiled for this crate's own tests
//! (`cfg(test)`) and, through the `testkit` feature (off by default), for
//! consumer test harnesses - a `kern-shell` integration test cannot reach a
//! `#[cfg(test)]` module of another crate. It is never part of a default
//! library build; `serde`/`serde_json` are optional dependencies enabled by
//! that feature (and dev-dependencies for this crate's tests).
//!
//! A [`MetricsFixture`] is the shaped measurement of one text run - clusters
//! with their advances, the exact run advance, break opportunities and the
//! vertical metrics of the recorded font - captured from a shaping backend
//! (or written by hand) and checked in. [`ReplayMetrics`] replays it through
//! the ordinary [`TextMetrics`] hooks, so a layout recorded on a Windows host
//! can be re-run deterministically on any host.
//!
//! # Fixture format
//!
//! One JSON object, schema version 1:
//!
//! ```json
//! {
//!   "version": 1,
//!   "text": "a b",
//!   "run_advance": 16.0,
//!   "clusters": [
//!     {"start": 0, "end": 1, "advance": 8.0},
//!     {"start": 1, "end": 2, "advance": 4.0},
//!     {"start": 2, "end": 3, "advance": 8.0}
//!   ],
//!   "breaks": [2],
//!   "line_height": 20.0,
//!   "ascent": 15.0,
//!   "space_advance": 8.0
//! }
//! ```
//!
//! - `text`: the run, UTF-8.
//! - `clusters`: the shaped clusters, tiling `text` in order, each with its
//!   byte range and exact advance (the [`TextMetrics::shape`] contract).
//! - `run_advance`: exact advance of the whole run; defaults to the cluster
//!   sum. It differs from it when shaping kerns across clusters.
//! - `breaks`: break opportunity byte offsets (the
//!   [`break_opportunities`](TextMetrics::break_opportunities) contract);
//!   defaults to the whitespace rule.
//! - `line_height` / `ascent`: vertical metrics of the recorded font;
//!   default to the mock's.
//! - `space_advance`: advance of a space, used for tab stops; `null` (the
//!   default) keeps the mock's.
//!
//! Unknown fields are rejected (`deny_unknown_fields`), so a fixture written
//! for a newer schema fails loudly instead of being half-read.

use serde::{Deserialize, Serialize};

use crate::metrics::{Cluster, MockMetrics, ShapedRun, TextMetrics};

/// A recorded measurement of one text run (schema version 1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MetricsFixture {
    /// Schema version; only `1` is understood.
    pub version: u32,
    /// The run text.
    pub text: String,
    /// Exact advance of the whole run; defaults to the cluster sum.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_advance: Option<f32>,
    /// Clusters tiling `text`, in order.
    pub clusters: Vec<FixtureCluster>,
    /// Break opportunity byte offsets.
    #[serde(default)]
    pub breaks: Vec<usize>,
    /// Line height of the recorded font.
    #[serde(default = "mock_line_height")]
    pub line_height: f32,
    /// Baseline distance of the recorded font.
    #[serde(default = "mock_ascent")]
    pub ascent: f32,
    /// Advance of a space, for tab stops; `None` keeps the mock's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_advance: Option<f32>,
}

/// One recorded cluster: a byte range of the run and its exact advance.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FixtureCluster {
    /// Cluster start, a byte offset into the run.
    pub start: usize,
    /// Cluster end, a byte offset into the run.
    pub end: usize,
    /// Exact advance of the cluster.
    pub advance: f32,
}

fn mock_line_height() -> f32 {
    MockMetrics::LINE_HEIGHT
}

fn mock_ascent() -> f32 {
    MockMetrics::ASCENT
}

/// Why a fixture could not be loaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplayError {
    message: String,
}

impl ReplayError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl From<serde_json::Error> for ReplayError {
    fn from(error: serde_json::Error) -> Self {
        Self::new(error.to_string())
    }
}

impl std::fmt::Display for ReplayError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ReplayError {}

impl MetricsFixture {
    /// The fixture's shaped run.
    pub fn shaped(&self) -> ShapedRun {
        let clusters: Vec<Cluster> = self
            .clusters
            .iter()
            .map(|cluster| Cluster {
                range: cluster.start..cluster.end,
                advance: cluster.advance,
            })
            .collect();
        let advance = self.run_advance.unwrap_or_else(|| {
            clusters
                .iter()
                .fold(0.0f32, |x, cluster| x + cluster.advance)
        });
        ShapedRun { clusters, advance }
    }

    /// Validate every recorded value; `Err` names the first problem.
    pub fn validate(&self) -> Result<(), ReplayError> {
        if self.version != 1 {
            return Err(ReplayError::new(format!(
                "unsupported fixture version {}",
                self.version
            )));
        }
        let shaped = self.shaped();
        if !shaped.is_valid_for(&self.text) {
            return Err(ReplayError::new(
                "clusters must tile the text with finite, non-negative advances \
                 and a finite total that does not undercut the last cluster",
            ));
        }
        // A tab's advance is position-dependent and layout always makes it its
        // own atom: a multi-char cluster spanning one would be silently
        // re-measured per char, discarding the recorded total.
        for cluster in &self.clusters {
            let piece = &self.text[cluster.start..cluster.end];
            if piece.chars().count() > 1 && piece.contains('\t') {
                return Err(ReplayError::new(
                    "a tab must be its own cluster, never inside a multi-char one",
                ));
            }
        }
        // The cluster sum must not overflow even when the recorded total is
        // finite: layout adds it up left to right.
        let sum = shaped
            .clusters
            .iter()
            .fold(0.0f32, |x, cluster| x + cluster.advance);
        if !sum.is_finite() {
            return Err(ReplayError::new("cluster advances overflow f32"));
        }
        for offset in &self.breaks {
            if *offset > self.text.len() || !self.text.is_char_boundary(*offset) {
                return Err(ReplayError::new(format!(
                    "break offset {offset} is not a char boundary of the text"
                )));
            }
        }
        if !self.line_height.is_finite() || self.line_height < 0.0 {
            return Err(ReplayError::new("line_height must be finite and >= 0"));
        }
        if !self.ascent.is_finite() {
            return Err(ReplayError::new("ascent must be finite"));
        }
        if let Some(space) = self.space_advance {
            if !space.is_finite() || space <= 0.0 {
                return Err(ReplayError::new(
                    "space_advance must be finite and positive",
                ));
            }
        }
        Ok(())
    }
}

/// Replays one [`MetricsFixture`] through [`TextMetrics`].
///
/// A run equal to the fixture text is answered exactly from the recording -
/// the whole run at once, so repeated cluster texts cannot collapse and
/// cross-cluster kerning is preserved. Any other run falls back to
/// [`MockMetrics`]'s defaults, deliberately: a fixture may describe one run of
/// a larger document. [`covers`](Self::covers) reports which runs are
/// replayed, and `advance(ch)` is always the mock table (a per-char hook cannot
/// tell two occurrences of the same char apart).
#[derive(Debug, Clone)]
pub struct ReplayMetrics {
    base: MockMetrics,
    fixture: MetricsFixture,
}

impl ReplayMetrics {
    /// Replay `fixture`, validating it first.
    pub fn new(fixture: MetricsFixture) -> Result<Self, ReplayError> {
        fixture.validate()?;
        Ok(Self {
            base: MockMetrics::monospace(),
            fixture,
        })
    }

    /// Parse and replay a JSON fixture.
    pub fn from_json(json: &str) -> Result<Self, ReplayError> {
        let fixture: MetricsFixture = serde_json::from_str(json)?;
        Self::new(fixture)
    }

    /// Whether a run of `text` is replayed by the fixture (otherwise the mock
    /// answers it).
    pub fn covers(&self, text: &str) -> bool {
        text == self.fixture.text
    }

    fn shaped(&self, text: &str) -> Option<ShapedRun> {
        self.covers(text).then(|| self.fixture.shaped())
    }
}

impl TextMetrics for ReplayMetrics {
    fn advance(&self, ch: char) -> f32 {
        self.base.advance(ch)
    }

    fn widget_advance(&self, widget: &kern_core::WidgetKind) -> f32 {
        self.base.widget_advance(widget)
    }

    fn line_height(&self) -> f32 {
        self.fixture.line_height
    }

    fn ascent(&self) -> f32 {
        self.fixture.ascent
    }

    fn tab_advance(&self, x: f32) -> f32 {
        match self.fixture.space_advance {
            Some(space) => {
                let stop = 4.0 * space;
                if !stop.is_finite() || stop <= 0.0 {
                    return 0.0;
                }
                if !x.is_finite() {
                    return stop;
                }
                stop - x.rem_euclid(stop)
            }
            None => self.base.tab_advance(x),
        }
    }

    fn break_opportunities(&self, text: &str) -> Vec<usize> {
        if self.covers(text) {
            self.fixture.breaks.clone()
        } else {
            self.base.break_opportunities(text)
        }
    }

    fn run_advance(&self, text: &str) -> f32 {
        self.shaped(text)
            .map_or_else(|| self.base.run_advance(text), |run| run.advance)
    }

    fn cluster_starts(&self, text: &str) -> Vec<usize> {
        match self.shaped(text) {
            Some(run) => run
                .clusters
                .iter()
                .map(|cluster| cluster.range.start)
                .collect(),
            None => self.base.cluster_starts(text),
        }
    }

    fn shape(&self, text: &str) -> ShapedRun {
        self.shaped(text).unwrap_or_else(|| self.base.shape(text))
    }

    fn fingerprint(&self) -> Option<u64> {
        // Fold every fixture input: equal fingerprints promise identical
        // measurement (the fallback is the same mock for both).
        const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
        const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;
        let mut hash = FNV_OFFSET;
        let mut fold = |value: u64| {
            for byte in value.to_le_bytes() {
                hash ^= u64::from(byte);
                hash = hash.wrapping_mul(FNV_PRIME);
            }
        };
        fold(self.fixture.version as u64);
        for byte in self.fixture.text.bytes() {
            fold(u64::from(byte));
        }
        for cluster in &self.fixture.clusters {
            fold(cluster.start as u64);
            fold(cluster.end as u64);
            fold(u64::from(cluster.advance.to_bits()));
        }
        for offset in &self.fixture.breaks {
            fold(*offset as u64);
        }
        for value in [
            self.fixture.run_advance,
            Some(self.fixture.line_height),
            Some(self.fixture.ascent),
            self.fixture.space_advance,
        ] {
            match value {
                Some(value) => {
                    fold(1);
                    fold(u64::from(value.to_bits()));
                }
                None => fold(0),
            }
        }
        Some(hash)
    }
}

/// One override of [`ShapedMockMetrics`]: the exact run text, its shaped
/// measurement and (optionally) its break opportunities.
#[derive(Debug, Clone, PartialEq)]
pub struct ShapedEntry {
    /// The run text this entry applies to.
    pub text: String,
    /// The shaped measurement of the run.
    pub run: ShapedRun,
    /// Break opportunities; `None` keeps the mock's whitespace rule.
    pub breaks: Option<Vec<usize>>,
}

impl ShapedEntry {
    /// An entry for `text`, measured as `run`.
    ///
    /// Panics when `run` violates the [`TextMetrics::shape`] contract for
    /// `text` - a test double that silently accepted NaN or untiled clusters
    /// would hide exactly the bugs it is meant to expose.
    pub fn new(text: impl Into<String>, run: ShapedRun) -> Self {
        let text = text.into();
        assert!(
            run.is_valid_for(&text),
            "invalid shaped run for {text:?}: {run:?}"
        );
        Self {
            text,
            run,
            breaks: None,
        }
    }

    /// This entry with explicit break opportunities.
    pub fn with_breaks(mut self, breaks: Vec<usize>) -> Self {
        self.breaks = Some(breaks);
        self
    }
}

/// A [`MockMetrics`] whose [`shape`](TextMetrics::shape) is overridden per
/// exact run text (test support; see [`ShapedEntry`]).
#[derive(Debug, Clone)]
pub struct ShapedMockMetrics {
    base: MockMetrics,
    entries: Vec<ShapedEntry>,
}

impl Default for ShapedMockMetrics {
    fn default() -> Self {
        Self {
            base: MockMetrics::monospace(),
            entries: Vec::new(),
        }
    }
}

impl ShapedMockMetrics {
    /// The monospace mock with no shaped runs (identical to it).
    pub fn new() -> Self {
        Self::default()
    }

    /// Add one shaped run (later entries with the same text win).
    pub fn with_entry(mut self, entry: ShapedEntry) -> Self {
        self.entries.push(entry);
        self
    }

    fn entry(&self, text: &str) -> Option<&ShapedEntry> {
        self.entries.iter().rev().find(|entry| entry.text == text)
    }
}

impl TextMetrics for ShapedMockMetrics {
    fn advance(&self, ch: char) -> f32 {
        self.base.advance(ch)
    }

    fn widget_advance(&self, widget: &kern_core::WidgetKind) -> f32 {
        self.base.widget_advance(widget)
    }

    fn line_height(&self) -> f32 {
        self.base.line_height()
    }

    fn ascent(&self) -> f32 {
        self.base.ascent()
    }

    fn tab_advance(&self, x: f32) -> f32 {
        self.base.tab_advance(x)
    }

    fn break_opportunities(&self, text: &str) -> Vec<usize> {
        match self.entry(text).and_then(|entry| entry.breaks.clone()) {
            Some(breaks) => breaks,
            None => self.base.break_opportunities(text),
        }
    }

    fn run_advance(&self, text: &str) -> f32 {
        self.entry(text)
            .map_or_else(|| self.base.run_advance(text), |entry| entry.run.advance)
    }

    fn cluster_starts(&self, text: &str) -> Vec<usize> {
        match self.entry(text) {
            Some(entry) => entry
                .run
                .clusters
                .iter()
                .map(|cluster| cluster.range.start)
                .collect(),
            None => self.base.cluster_starts(text),
        }
    }

    fn shape(&self, text: &str) -> ShapedRun {
        self.entry(text)
            .map(|entry| entry.run.clone())
            .unwrap_or_else(|| self.base.shape(text))
    }

    fn fingerprint(&self) -> Option<u64> {
        if self.entries.is_empty() {
            self.base.fingerprint()
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use std::ops::Range;

    use kern_core::BlockIndex;

    use super::*;
    use crate::layout::Layout;
    use crate::metrics::MockMetrics;

    fn cluster(start: usize, end: usize, advance: f32) -> FixtureCluster {
        FixtureCluster {
            start,
            end,
            advance,
        }
    }

    /// A fixture with the mock vertical metrics and no extra fields.
    fn fixture(text: &str, clusters: Vec<FixtureCluster>) -> MetricsFixture {
        MetricsFixture {
            version: 1,
            text: text.to_string(),
            run_advance: None,
            clusters,
            breaks: Vec::new(),
            line_height: MockMetrics::LINE_HEIGHT,
            ascent: MockMetrics::ASCENT,
            space_advance: None,
        }
    }

    fn lay_out<M: TextMetrics>(text: &str, metrics: M) -> Layout<M> {
        Layout::build_with_metrics(&BlockIndex::new(text), 1000.0, metrics)
    }

    #[test]
    fn json_round_trips_and_rejects_unknown_fields() {
        let fixture = MetricsFixture {
            version: 1,
            text: "é中🙂 \"q\" \\ \n\t".to_string(),
            run_advance: Some(30.0),
            clusters: vec![cluster(0, 2, 8.0), cluster(2, 5, 16.0), cluster(5, 9, 6.0)],
            breaks: vec![2, 5],
            line_height: 40.0,
            ascent: 30.0,
            space_advance: Some(4.0),
        };
        let json = serde_json::to_string(&fixture).expect("serialize");
        assert_eq!(
            serde_json::from_str::<MetricsFixture>(&json).expect("parse"),
            fixture
        );
        // A field from a future schema fails loudly instead of being ignored.
        let mut value: serde_json::Value = serde_json::from_str(&json).expect("value");
        value["future_field"] = serde_json::json!(1);
        assert!(serde_json::from_value::<MetricsFixture>(value).is_err());
    }

    #[test]
    fn malformed_json_is_an_error_not_a_panic() {
        // F-AR-002: a \u escape whose four-byte window cuts a multibyte char.
        for json in [
            "{\"version\":1,\"text\":\"\\u12€\",\"clusters\":[]}",
            "{\"version\":1,\"text\":\"\\u000é\",\"clusters\":[]}",
            "{\"version\":1,\"text\":\"\\ud800\",\"clusters\":[]}",
            "{\"version\":1,\"text\":\"a\nb\",\"clusters\":[]}",
            "{\"version\":1,\"text\":\"a\",\"clusters\":[],\"x\":+-}",
            "{",
            "[1, 2]",
            "",
        ] {
            assert!(
                ReplayMetrics::from_json(json).is_err(),
                "{json:?} must be an error"
            );
        }
        // Valid JSON with a shape the schema rejects (clusters do not tile).
        assert!(ReplayMetrics::from_json(
            "{\"version\":1,\"text\":\"ab\",\"clusters\":[{\"start\":0,\"end\":1,\"advance\":8}]}"
        )
        .is_err());
    }

    #[test]
    fn invalid_fixtures_are_rejected() {
        let base = fixture("ab", vec![cluster(0, 1, 8.0), cluster(1, 2, 8.0)]);
        assert!(ReplayMetrics::new(base.clone()).is_ok());
        for bad in [
            MetricsFixture {
                version: 2,
                ..base.clone()
            },
            // A gap in the clusters.
            MetricsFixture {
                clusters: vec![cluster(0, 1, 8.0)],
                ..base.clone()
            },
            // A cluster past the text.
            MetricsFixture {
                clusters: vec![cluster(0, 3, 8.0)],
                ..base.clone()
            },
            // NaN and negative advances.
            MetricsFixture {
                clusters: vec![cluster(0, 1, f32::NAN), cluster(1, 2, 8.0)],
                ..base.clone()
            },
            MetricsFixture {
                clusters: vec![cluster(0, 1, -8.0), cluster(1, 2, 8.0)],
                ..base.clone()
            },
            // Individually finite but overflowing when summed.
            MetricsFixture {
                clusters: vec![cluster(0, 1, f32::MAX), cluster(1, 2, f32::MAX)],
                ..base.clone()
            },
            // Out-of-range and non-boundary break offsets.
            MetricsFixture {
                breaks: vec![3],
                ..base.clone()
            },
            // Vertical metrics and tab stops.
            MetricsFixture {
                line_height: f32::NAN,
                ..base.clone()
            },
            MetricsFixture {
                space_advance: Some(0.0),
                ..base.clone()
            },
            // A tab inside a multi-char cluster ("a\t"): layout would
            // silently re-measure it per char.
            MetricsFixture {
                clusters: vec![cluster(0, 2, 10.0), cluster(2, 3, 8.0)],
                ..fixture("a\tb", Vec::new())
            },
        ] {
            assert!(ReplayMetrics::new(bad.clone()).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn repeated_cluster_texts_replay_in_order() {
        // F-AR-001: "abab" records 8 for the first "ab" and 16 for the second.
        // Keying by text collapsed them; the whole run replays in order.
        let metrics = ReplayMetrics::new(MetricsFixture {
            run_advance: Some(24.0),
            clusters: vec![cluster(0, 2, 8.0), cluster(2, 4, 16.0)],
            ..fixture("abab", Vec::new())
        })
        .expect("valid fixture");
        let layout = lay_out("abab", metrics.clone());
        assert_eq!(layout.lines()[0].width, 24.0);
        assert_eq!(metrics.shape("abab").clusters[1].advance, 16.0);
    }

    #[test]
    fn cross_cluster_kerning_reaches_the_line_width() {
        // F-TR-001/F-AR-003: "AV" shapes to 10, not 6 + 6.
        let metrics = ShapedMockMetrics::new().with_entry(ShapedEntry::new(
            "AV",
            ShapedRun::from_clusters([(0..1, 6.0), (1..2, 6.0)]).with_advance(10.0),
        ));
        let layout = lay_out("AV", metrics);
        assert_eq!(layout.lines()[0].width, 10.0);
    }

    #[test]
    fn a_shaped_run_total_is_not_ignored() {
        // F-AR-004: a multi-cluster run's declared total reaches layout.
        let metrics = ShapedMockMetrics::new().with_entry(ShapedEntry::new(
            "abcd",
            ShapedRun::from_clusters([(0..1, 8.0), (1..2, 8.0), (2..3, 8.0), (3..4, 8.0)])
                .with_advance(100.0),
        ));
        let layout = lay_out("abcd", metrics);
        assert_eq!(layout.lines()[0].width, 100.0);
        // Caret x inside the run is the cluster prefix; the residual sits on
        // the last cluster only.
        assert_eq!(layout.caret_rect(3).unwrap().x, 24.0);
        assert_eq!(layout.caret_rect(4).unwrap().x, 100.0);
    }

    #[test]
    fn tabs_use_the_fixtures_space_advance() {
        // F-AR-005: stop = 4 * 4 = 16; a tab at x 4 advances 12.
        let recorded = ReplayMetrics::new(MetricsFixture {
            run_advance: Some(8.0),
            clusters: vec![cluster(0, 1, 4.0), cluster(1, 2, 0.0), cluster(2, 3, 4.0)],
            space_advance: Some(4.0),
            ..fixture("a\tb", Vec::new())
        })
        .expect("valid fixture");
        let layout = lay_out("a\tb", recorded);
        assert_eq!(layout.lines()[0].width, 4.0 + 12.0 + 4.0);
        // Without a recorded space the mock's 8 px stops apply (a tab at 4
        // advances 28).
        let mock_stops = ReplayMetrics::new(MetricsFixture {
            run_advance: Some(8.0),
            clusters: vec![cluster(0, 1, 4.0), cluster(1, 2, 0.0), cluster(2, 3, 4.0)],
            ..fixture("a\tb", Vec::new())
        })
        .expect("valid fixture");
        let layout = lay_out("a\tb", mock_stops);
        assert_eq!(layout.lines()[0].width, 4.0 + 28.0 + 4.0);
    }

    #[test]
    fn vertical_metrics_replay() {
        // F-TR-005: line height and ascent come from the recording.
        let metrics = ReplayMetrics::new(MetricsFixture {
            line_height: 40.0,
            ascent: 30.0,
            ..fixture("ab", vec![cluster(0, 1, 8.0), cluster(1, 2, 8.0)])
        })
        .expect("valid fixture");
        let layout = lay_out("ab", metrics);
        assert_eq!(layout.lines()[0].height, 40.0);
        assert_eq!(layout.lines()[0].baseline, 30.0);
        assert_eq!(layout.total_height(), 40.0);
    }

    #[test]
    fn uncovered_runs_fall_back_to_the_mock() {
        let metrics =
            ReplayMetrics::new(fixture("ab", vec![cluster(0, 2, 20.0)])).expect("valid fixture");
        assert!(metrics.covers("ab"));
        assert!(!metrics.covers("cd"));
        let layout = lay_out("ab\n\ncd", metrics);
        assert_eq!(layout.lines()[0].width, 20.0);
        assert_eq!(layout.lines()[1].width, 16.0, "mock advance for \"cd\"");
    }

    #[test]
    fn fingerprints_distinguish_fixtures() {
        let a = ReplayMetrics::new(fixture("ab", vec![cluster(0, 2, 8.0)])).expect("valid");
        let b = ReplayMetrics::new(fixture("ab", vec![cluster(0, 2, 8.0)])).expect("valid");
        let c = ReplayMetrics::new(fixture("ab", vec![cluster(0, 2, 12.0)])).expect("valid");
        assert_eq!(a.fingerprint(), b.fingerprint());
        assert_ne!(a.fingerprint(), c.fingerprint());
        assert_eq!(
            ShapedMockMetrics::new().fingerprint(),
            MockMetrics::monospace().fingerprint()
        );
    }

    #[test]
    fn shaped_entries_are_validated() {
        // F-AR-006: NaN clusters are rejected at construction.
        let invalid = std::panic::catch_unwind(|| {
            ShapedEntry::new(
                "ab",
                ShapedRun::from_clusters([(0..1, f32::NAN), (1..2, 8.0)]),
            )
        });
        assert!(invalid.is_err(), "NaN advance must be rejected");
    }

    #[test]
    fn hit_testing_is_total_for_huge_shaped_advances() {
        // A finite but enormous advance must not panic in the x clamp.
        let metrics = ShapedMockMetrics::new().with_entry(ShapedEntry::new(
            "ab",
            ShapedRun::from_clusters([(0..1, f32::MAX), (1..2, 8.0)]).with_advance(f32::MAX),
        ));
        let layout = lay_out("ab", metrics);
        assert!(layout.lines()[0].width.is_finite());
        assert!(layout
            .offset_at_point(crate::geometry::Point::new(1.0, 5.0))
            .is_some());
        assert!(layout
            .offset_at_point(crate::geometry::Point::new(f32::INFINITY, 5.0))
            .is_some());
    }

    #[test]
    fn shaped_mock_overrides_only_listed_runs() {
        let shaped = ShapedMockMetrics::new().with_entry(
            ShapedEntry::new("ab", ShapedRun::from_clusters([(0..2, 20.0)])).with_breaks(vec![2]),
        );
        assert_eq!(shaped.run_advance("ab"), 20.0);
        assert_eq!(shaped.cluster_starts("ab"), vec![0]);
        assert_eq!(shaped.break_opportunities("ab"), vec![2]);
        // Not listed: the mock defaults.
        assert_eq!(shaped.run_advance("a b"), 24.0);
        assert_eq!(shaped.cluster_starts("xy"), vec![0, 1, 2]);
        assert_eq!(shaped.break_opportunities("x y"), vec![2]);
    }

    #[test]
    fn fixture_ranges_stay_usable() {
        // Compile-time proof that the helper types expose plain ranges.
        let range: Range<usize> = 0..1;
        let shaped = MetricsFixture {
            clusters: vec![cluster(range.start, range.end, 8.0)],
            ..fixture("a", Vec::new())
        };
        assert_eq!(shaped.shaped().clusters[0].range, 0..1);
    }

    #[test]
    fn cluster_advances_sum_to_the_line_width_without_tabs() {
        // F-TR-014: tab atoms are position-dependent and excluded; for
        // tab-free text the cluster sum, the run total and the line width
        // agree.
        let metrics = ReplayMetrics::new(MetricsFixture {
            run_advance: Some(32.0),
            clusters: vec![
                cluster(0, 3, 12.0),
                cluster(3, 4, 8.0),
                cluster(4, 5, 4.0),
                cluster(5, 6, 8.0),
            ],
            ..fixture("e\u{301}x y", Vec::new())
        })
        .expect("valid fixture");
        let layout = lay_out("e\u{301}x y", metrics.clone());
        let shaped = metrics.shape("e\u{301}x y");
        let sum = shaped
            .clusters
            .iter()
            .fold(0.0f32, |x, cluster| x + cluster.advance);
        assert_eq!(sum, layout.lines()[0].width);
        assert_eq!(shaped.advance, layout.lines()[0].width);
    }

    #[test]
    fn hit_testing_does_not_re_shape_a_cached_line() {
        use kern_core::Reveal;

        use crate::engine::LayoutEngine;
        use crate::metrics::CountingMetrics;

        let metrics = CountingMetrics::new(ShapedMockMetrics::new().with_entry(ShapedEntry::new(
            "a b",
            ShapedRun::from_clusters([(0..1, 8.0), (1..2, 4.0), (2..3, 8.0)]),
        )));
        let layout = Layout::build_with_metrics(&BlockIndex::new("a b"), 1000.0, metrics.clone());
        assert!(metrics.counts().chars > 0, "the build measured the line");
        metrics.reset();
        // The first query fills the per-line cache; every later one is free.
        layout.caret_rect(0);
        assert!(metrics.counts().chars > 0, "the first query shapes");
        metrics.reset();
        for _ in 0..4 {
            for source in 0..=3 {
                layout.caret_rect(source);
            }
            layout.offset_at_point(crate::geometry::Point::new(10.0, 5.0));
        }
        assert_eq!(
            metrics.counts(),
            Default::default(),
            "hit testing reuses the cached atoms"
        );

        // The incremental view caches per slot too.
        let index = BlockIndex::new("a b");
        let mut engine = LayoutEngine::new(&index, 1000.0, metrics.clone());
        metrics.reset();
        {
            let view = engine.layout();
            view.caret_rect(1);
            assert!(metrics.counts().chars > 0, "the view's first query shapes");
            metrics.reset();
            view.caret_rect(1);
            view.offset_at_point(crate::geometry::Point::new(10.0, 5.0));
        }
        assert_eq!(
            metrics.counts(),
            Default::default(),
            "view hit testing reuses the cached atoms"
        );
        let idle = engine.sync(&index, 1000.0, Reveal::NONE);
        assert!(idle.is_empty());
    }
}
