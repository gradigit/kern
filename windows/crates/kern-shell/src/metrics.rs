//! The metrics seam settings apply through.
//!
//! [`ConfigMetrics`] is how a [`Config`] reaches layout: the app rebuilds its
//! text metrics from the config when settings change
//! ([`App::handle`](crate::App::handle)`(Event::SettingsChanged)`), so font
//! size and tab width are measured, never special-cased by the editor.
//!
//! [`TabbedMetrics`] is the config-aware wrapper a host measures through: it
//! delegates everything to its base metrics except tab stops, which come from
//! [`Config::tab_width`] instead of the default four-space rule. The mock
//! metrics honors font size only (its advance table is fixed); wrapping it in
//! `TabbedMetrics` is how a headless test exercises tab width.

use kern_core::WidgetKind;
use kern_layout::{ShapeStyle, ShapedRun, WidgetSize};
use kern_view::{MockMetrics, TextMetrics};

use crate::config::{Config, DEFAULT_FONT_SIZE};

/// Line height per point of the mock metrics (`20 px / 16 pt`).
const MOCK_LINE_HEIGHT_PER_POINT: f32 = MockMetrics::LINE_HEIGHT / DEFAULT_FONT_SIZE;

/// Baseline per point of the mock metrics (`15 px / 16 pt`).
const MOCK_ASCENT_PER_POINT: f32 = MockMetrics::ASCENT / DEFAULT_FONT_SIZE;

/// Text metrics that can be rebuilt from a [`Config`].
///
/// The app applies a settings change through this trait: font size (and any
/// other metric-owned setting) becomes new metrics passed to
/// [`EditorState::set_metrics`](kern_view::EditorState::set_metrics), which
/// re-lays out and preserves the caret.
pub trait ConfigMetrics: TextMetrics + Clone {
    /// These metrics with `config` applied, or `None` when the backend cannot
    /// represent it (the app then keeps its current metrics and settings
    /// rather than claiming a config it does not measure with).
    fn with_config(&self, config: &Config) -> Option<Self>;
}

impl ConfigMetrics for MockMetrics {
    /// Font size scales the line height and baseline; tab width is not
    /// representable (the mock's tab stops are the default four-space rule) -
    /// wrap it in [`TabbedMetrics`] for that.
    fn with_config(&self, config: &Config) -> Option<Self> {
        Some(
            self.with_line_height(config.font_size * MOCK_LINE_HEIGHT_PER_POINT)
                .with_ascent(config.font_size * MOCK_ASCENT_PER_POINT),
        )
    }
}

/// Metrics whose tab stops are `tab_width` columns instead of the default
/// four-space rule; every other measurement is the base's.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TabbedMetrics<M> {
    base: M,
    tab_width: usize,
    document_layout: bool,
}

impl<M> TabbedMetrics<M> {
    /// `base` with tab stops every `tab_width` columns (`0` is treated as 1).
    pub fn new(base: M, tab_width: usize) -> Self {
        Self {
            base,
            tab_width: tab_width.max(1),
            document_layout: false,
        }
    }

    /// Apply the editor's heading scale, margins and container spacing.
    pub fn with_document_layout(mut self) -> Self {
        self.document_layout = true;
        self
    }

    /// The wrapped metrics.
    pub fn base(&self) -> &M {
        &self.base
    }

    /// The number of columns between tab stops.
    pub fn tab_width(&self) -> usize {
        self.tab_width
    }
}

impl<M: TextMetrics> TextMetrics for TabbedMetrics<M> {
    fn document_layout(&self) -> bool {
        self.document_layout || self.base.document_layout()
    }

    fn indent_columns(&self) -> usize {
        self.tab_width
    }

    fn advance(&self, ch: char) -> f32 {
        self.base.advance(ch)
    }

    fn advance_styled(&self, ch: char, style: ShapeStyle) -> f32 {
        // A wrapper must forward the styled hooks or the outermost layer of the
        // real stack silently measures every style regular.
        self.base.advance_styled(ch, style)
    }

    fn widget_advance(&self, widget: &WidgetKind) -> f32 {
        self.base.widget_advance(widget)
    }

    fn widget_size(&self, widget: &WidgetKind) -> WidgetSize {
        self.base.widget_size(widget)
    }

    fn line_height(&self) -> f32 {
        self.base.line_height()
    }

    fn ascent(&self) -> f32 {
        self.base.ascent()
    }

    /// The next stop, `tab_width` space advances apart.
    ///
    /// Same contract as the default: a non-finite pen position advances a
    /// full stop, a pen exactly on a stop advances a full stop, and metrics
    /// without a positive space advance have no tab stops.
    fn tab_advance(&self, x: f32) -> f32 {
        let stop = self.tab_width as f32 * self.base.advance(' ');
        if !stop.is_finite() || stop <= 0.0 {
            return 0.0;
        }
        if !x.is_finite() {
            return stop;
        }
        stop - x.rem_euclid(stop)
    }

    fn break_opportunities(&self, text: &str) -> Vec<usize> {
        self.base.break_opportunities(text)
    }

    fn run_advance(&self, text: &str) -> f32 {
        self.base.run_advance(text)
    }

    fn cluster_starts(&self, text: &str) -> Vec<usize> {
        self.base.cluster_starts(text)
    }

    fn shape(&self, text: &str) -> ShapedRun {
        self.base.shape(text)
    }

    fn shape_styled(&self, text: &str, style: ShapeStyle) -> ShapedRun {
        // See `advance_styled`: the wrapper must not swallow the style.
        self.base.shape_styled(text, style)
    }

    /// The base's fingerprint folded with the tab width: two metrics with the
    /// same base but different stops do not measure tabs identically, so they
    /// must never compare equal (the layout would skip its re-measure).
    fn fingerprint(&self) -> Option<u64> {
        self.base.fingerprint().map(|hash| {
            hash.wrapping_mul(0x0000_0100_0000_01b3)
                .wrapping_add(self.tab_width as u64)
                .wrapping_mul(2)
                .wrapping_add(self.document_layout as u64)
        })
    }
}

impl<M: ConfigMetrics> ConfigMetrics for TabbedMetrics<M> {
    fn with_config(&self, config: &Config) -> Option<Self> {
        Some(Self {
            base: self.base.with_config(config)?,
            tab_width: config.tab_width.max(1),
            document_layout: self.document_layout,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_stops_come_from_the_tab_width() {
        // 8 px per space: 4 columns is the default 32 px stop, 8 columns 64.
        let four = TabbedMetrics::new(MockMetrics::monospace(), 4);
        assert_eq!(four.tab_advance(0.0), 32.0);
        assert_eq!(four.tab_advance(8.0), 24.0);
        assert_eq!(four.tab_advance(32.0), 32.0);
        let eight = TabbedMetrics::new(MockMetrics::monospace(), 8);
        assert_eq!(eight.tab_advance(0.0), 64.0);
        assert_eq!(eight.tab_advance(32.0), 32.0);
        // Degenerate inputs keep the default's contract.
        assert_eq!(eight.tab_advance(f32::INFINITY), 64.0);
        let flat = TabbedMetrics::new(MockMetrics::monospace().with_line_height(0.0), 4);
        assert_eq!(
            flat.tab_advance(0.0),
            32.0,
            "tab stops depend on the space advance, not the line height"
        );
    }

    #[test]
    fn a_zero_tab_width_is_one_column() {
        let metrics = TabbedMetrics::new(MockMetrics::monospace(), 0);
        assert_eq!(metrics.tab_width(), 1);
        assert_eq!(metrics.tab_advance(0.0), 8.0);
    }

    #[test]
    fn everything_but_tabs_delegates() {
        let base = MockMetrics::proportional();
        let metrics = TabbedMetrics::new(base, 6);
        for ch in ['a', ' ', '中', '👍', '\t'] {
            assert_eq!(metrics.advance(ch), base.advance(ch));
        }
        assert_eq!(metrics.line_height(), base.line_height());
        assert_eq!(metrics.ascent(), base.ascent());
        assert_eq!(
            metrics.break_opportunities("a b"),
            base.break_opportunities("a b")
        );
        assert_eq!(metrics.run_advance("ab"), base.run_advance("ab"));
        assert_eq!(metrics.cluster_starts("ab"), base.cluster_starts("ab"));
        assert_eq!(metrics.shape("ab"), base.shape("ab"));
    }

    #[test]
    fn the_fingerprint_includes_the_tab_width() {
        let base = MockMetrics::monospace();
        assert_eq!(
            TabbedMetrics::new(base, 4).fingerprint(),
            TabbedMetrics::new(base, 4).fingerprint()
        );
        assert_ne!(
            TabbedMetrics::new(base, 4).fingerprint(),
            TabbedMetrics::new(base, 8).fingerprint(),
            "different stops never compare equal"
        );
    }

    #[test]
    fn with_config_applies_font_size_and_tab_width() {
        let metrics = TabbedMetrics::new(MockMetrics::monospace(), 4);
        let config = Config {
            font_size: 24.0,
            tab_width: 2,
            ..Config::default()
        };
        let configured = metrics.with_config(&config).expect("representable");
        assert_eq!(configured.tab_width(), 2);
        assert_eq!(configured.line_height(), 30.0);
        assert_eq!(configured.ascent(), 22.5);
    }

    #[test]
    fn the_styled_hooks_are_forwarded() {
        /// A base whose bold measurement is distinct from its plain one, so a
        /// swallowed style is visible.
        #[derive(Debug, Clone, Copy)]
        struct StyledBase(MockMetrics);

        impl TextMetrics for StyledBase {
            fn advance(&self, ch: char) -> f32 {
                self.0.advance(ch)
            }

            fn advance_styled(&self, ch: char, style: ShapeStyle) -> f32 {
                if style == ShapeStyle::BOLD {
                    1.0
                } else {
                    self.0.advance(ch)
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

            fn shape_styled(&self, text: &str, style: ShapeStyle) -> ShapedRun {
                if style == ShapeStyle::BOLD {
                    ShapedRun::single(text.len(), 1.0)
                } else {
                    self.0.shape(text)
                }
            }
        }

        let metrics = TabbedMetrics::new(StyledBase(MockMetrics::monospace()), 4);
        assert_eq!(metrics.advance_styled('a', ShapeStyle::BOLD), 1.0);
        assert_eq!(metrics.shape_styled("ab", ShapeStyle::BOLD).advance, 1.0);
        // The plain hooks still reach the base's plain ones.
        assert_eq!(metrics.advance('a'), MockMetrics::MONOSPACE_ADVANCE);
        assert_eq!(
            metrics.shape("ab").advance,
            2.0 * MockMetrics::MONOSPACE_ADVANCE
        );
    }
}
