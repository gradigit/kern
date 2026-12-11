//! The paint plan: one frame's drawable content, independent of the drawing
//! API.
//!
//! [`App::paint_plan`](crate::App::paint_plan) builds a [`PaintPlan`] from the
//! editor layout and viewport; a [`Painter`] backend (GDI on Windows, a
//! recording painter in tests) consumes it. Coordinates are window pixels with
//! the origin at the top-left of the client area, already scrolled.

use kern_core::StyleSet;
use kern_view::Rect;

use crate::app::FindField;
use crate::settings_sheet::SettingsRow;
use crate::theme::{Palette, Role};

/// An 8-bit sRGB color.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Color {
    /// Red channel.
    pub r: u8,
    /// Green channel.
    pub g: u8,
    /// Blue channel.
    pub b: u8,
}

impl Color {
    /// A color from its channels.
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    /// Opaque white.
    pub const WHITE: Self = Self::rgb(255, 255, 255);
    /// Opaque black.
    pub const BLACK: Self = Self::rgb(0, 0, 0);

    /// WCAG relative luminance: `0.2126 R + 0.7152 G + 0.0722 B` over
    /// linearized channels.
    pub fn relative_luminance(&self) -> f32 {
        let linear = |channel: u8| {
            let value = f32::from(channel) / 255.0;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(self.r) + 0.7152 * linear(self.g) + 0.0722 * linear(self.b)
    }

    /// WCAG contrast ratio between two colors, from 1 (identical) to 21
    /// (black against white). Symmetric.
    pub fn contrast_ratio(&self, other: Self) -> f32 {
        let (light, dark) = {
            let a = self.relative_luminance();
            let b = other.relative_luminance();
            if a >= b {
                (a, b)
            } else {
                (b, a)
            }
        };
        (light + 0.05) / (dark + 0.05)
    }
}

/// Semantic style of one text run.
///
/// This is the renderer-neutral form of the display map's
/// [`StyleSet`](kern_core::StyleSet): a backend maps it to colors, weights or
/// fonts, a test compares it directly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Style {
    /// Visible text with the Markdown styles that apply to it.
    Text {
        /// `*em*`.
        emphasis: bool,
        /// `**strong**`.
        strong: bool,
        /// `~~strike~~`.
        strikethrough: bool,
        /// A code span.
        code: bool,
        /// A link label.
        link: bool,
        /// Revealed Markdown syntax.
        marker: bool,
    },
    /// A widget placeholder (`U+FFFC`).
    Widget,
    /// Provisional IME composition text: drawn like text, underlined. It is
    /// an overlay, never part of the document.
    Composition,
}

impl Style {
    /// Plain text with no style.
    pub const PLAIN: Self = Self::Text {
        emphasis: false,
        strong: false,
        strikethrough: false,
        code: false,
        link: false,
        marker: false,
    };

    /// The style of a display map text entry.
    pub fn from_set(set: StyleSet) -> Self {
        Self::Text {
            emphasis: set.contains(StyleSet::EMPHASIS),
            strong: set.contains(StyleSet::STRONG),
            strikethrough: set.contains(StyleSet::STRIKETHROUGH),
            code: set.contains(StyleSet::CODE),
            link: set.contains(StyleSet::LINK) || set.contains(StyleSet::AUTOLINK),
            marker: set.contains(StyleSet::MARKER),
        }
    }

    /// The palette role this style paints with.
    ///
    /// Total: every style resolves. Revealed syntax wins over a link or code
    /// span it belongs to (a marker inside `[label](url)` stays a marker), and
    /// code wins over link when a style carries both.
    pub fn role(self) -> Role {
        match self {
            Style::Widget => Role::Widget,
            Style::Composition => Role::Composition,
            Style::Text { marker: true, .. } => Role::Marker,
            Style::Text { code: true, .. } => Role::Code,
            Style::Text { link: true, .. } => Role::Link,
            Style::Text { .. } => Role::Text,
        }
    }
}

/// One horizontal run of text on a line.
#[derive(Debug, Clone, PartialEq)]
pub struct TextRun {
    /// Left edge in window pixels.
    pub x: f32,
    /// Advance width in pixels: the sum of the run's character advances as the
    /// layout measured them. A shaper-backed painter can compare its own
    /// shaped width against it.
    pub width: f32,
    /// The text to draw (widget placeholders are `U+FFFC`).
    pub text: String,
    /// How to draw it.
    pub style: Style,
}

/// One horizontal span of the selection highlight on a line.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SelectionSpan {
    /// Left edge in window pixels.
    pub x: f32,
    /// Width in pixels (never negative).
    pub width: f32,
}

/// One horizontal span of a find match on a line, in window pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HitSpan {
    /// Left edge in window pixels.
    pub x: f32,
    /// Width in pixels (never negative).
    pub width: f32,
    /// Whether this span belongs to the active match (painted stronger).
    pub active: bool,
}

/// One visible line of the plan.
#[derive(Debug, Clone, PartialEq)]
pub struct LinePaint {
    /// Flat layout line index.
    pub line: usize,
    /// Top edge in window pixels (already scrolled).
    pub y: f32,
    /// Line height in pixels.
    pub height: f32,
    /// Baseline offset from `y` in pixels.
    pub baseline: f32,
    /// Text runs, left to right.
    pub runs: Vec<TextRun>,
    /// Find-match highlight spans in window pixels, drawn under the text.
    /// A match crossing a soft wrap has one span per line; the active match's
    /// spans carry `active` and are drawn over the selection.
    ///
    /// A match that lies only in hidden Markdown has zero display width and
    /// no span here: it is still counted and selectable, and the selection's
    /// caret reveal makes it visible on the next frame.
    pub hits: Vec<HitSpan>,
    /// Selection highlight spans in window pixels, drawn under the text.
    pub selection: Vec<SelectionSpan>,
    /// The provisional IME composition run on this line, if any: drawn over
    /// the text with an underline. It is an overlay, never a document edit.
    pub composition: Option<TextRun>,
    /// The caret rectangle, when the caret paints on this line and the window
    /// is focused.
    pub caret: Option<Rect>,
    /// Whether the caret is shown on this line: always `caret.is_some()`,
    /// carried explicitly so a painter can decide without unpacking geometry.
    pub caret_visible: bool,
}

/// The find strip drawn inside the client area below the editor.
///
/// The editor viewport is shrunk by the strip's height while it is open, so
/// `y` is the plan's editor height and the strip occupies `y..y + height` of
/// the client area.
#[derive(Debug, Clone, PartialEq)]
pub struct FindStrip {
    /// Top edge in window pixels: the editor viewport height.
    pub y: f32,
    /// Strip height in pixels.
    pub height: f32,
    /// The query text, as typed.
    pub query: String,
    /// The replacement text, as typed.
    pub replace: String,
    /// Whether the replacement row is shown (Ctrl+H).
    pub replace_visible: bool,
    /// The focused field, when the bar owns the keyboard.
    pub field: Option<FindField>,
    /// Number of matches (the capped count).
    pub match_count: usize,
    /// Whether the match list hit the cap: `match_count` is a lower bound.
    pub truncated: bool,
    /// Zero-based index of the active match, if any.
    pub active: Option<usize>,
    /// A one-line message (e.g. a refused replace-all), drawn instead of the
    /// plain count.
    pub status: Option<String>,
}

/// The settings sheet overlay drawn over the editor and the find strip.
///
/// It is a pure overlay: the editor underneath keeps its layout and tiling,
/// the panel is just drawn on top of it (the Win32 host paints it last).
#[derive(Debug, Clone, PartialEq)]
pub struct SheetPaint {
    /// The panel rectangle in window pixels.
    pub rect: Rect,
    /// One row per setting, top to bottom.
    pub rows: Vec<SheetRowPaint>,
    /// The hint line at the bottom of the panel.
    pub footer: String,
}

/// The generic list overlay (quick open, the outline) drawn over the editor
/// and the find strip, below the settings sheet.
///
/// Like the sheet it is a pure overlay: the editor keeps its layout underneath.
/// Every text is already elided to the panel by the app, and every row carries
/// its window-space position, so a painter only fills and draws.
#[derive(Debug, Clone, PartialEq)]
pub struct OverlayPaint {
    /// The panel rectangle in window pixels.
    pub rect: Rect,
    /// The query row's top edge in window pixels.
    pub query_y: f32,
    /// The query text (elided to the panel, marker and count included).
    pub query: String,
    /// The count text, right-aligned on the query row: `filtered/total`.
    ///
    /// Formatted once here so the painter and the plan cannot disagree about
    /// what is drawn.
    pub count: String,
    /// How many items match the query.
    pub filtered_count: usize,
    /// How many items the overlay holds in total.
    pub total_count: usize,
    /// The visible rows, top to bottom (the selected one is flagged).
    pub rows: Vec<OverlayRowPaint>,
    /// The message drawn in place of rows when none are shown (no matches, or
    /// no items at all).
    pub empty_message: Option<String>,
    /// The hint line's top edge in window pixels.
    pub footer_y: f32,
    /// The hint line at the bottom of the panel.
    pub footer: String,
}

/// One row of the list overlay: the item's label, its detail and whether it is
/// the selected row.
#[derive(Debug, Clone, PartialEq)]
pub struct OverlayRowPaint {
    /// The item's primary text (elided to its share of the row).
    pub label: String,
    /// The item's secondary text, right-aligned (elided; `None` when the item
    /// has none or nothing fits).
    pub detail: Option<String>,
    /// Whether this row is selected (the overlay's focus).
    pub selected: bool,
    /// Top edge in window pixels.
    pub y: f32,
    /// Row height in pixels: one line of text plus the gap below it.
    pub height: f32,
}

/// One row of the settings sheet: a label, its current value and whether it is
/// the selected row.
#[derive(Debug, Clone, PartialEq)]
pub struct SheetRowPaint {
    /// Which setting this row is.
    pub row: SettingsRow,
    /// Left-aligned label.
    pub label: String,
    /// Right-aligned current value.
    pub value: String,
    /// Whether this row is selected (the sheet's focus).
    pub selected: bool,
    /// Top edge in window pixels.
    pub y: f32,
    /// Row height in pixels: one line of text plus the gap below it.
    pub height: f32,
}

/// The status line drawn along the bottom of the client area.
///
/// The editor viewport is shrunk by the status height, so `rect` sits below
/// the editor (and below the find strip when it is open) and reaches the
/// bottom of the client area. It is always present; the option on
/// [`PaintPlan::status`] leaves room for a future "hide the status bar"
/// setting.
#[derive(Debug, Clone, PartialEq)]
pub struct StatusPaint {
    /// The whole strip in window pixels: full width, bottom row.
    pub rect: Rect,
    /// Labelled values in display order. A painter draws the first item at
    /// the left edge and the rest as one right-aligned group; labels are
    /// stable semantic keys, values the display text.
    pub items: Vec<(String, String)>,
}

/// Everything one frame draws.
#[derive(Debug, Clone, PartialEq)]
pub struct PaintPlan {
    /// Editor width in pixels.
    pub width: f32,
    /// Editor viewport height in pixels. The find strip and the status line
    /// sit below it, so the full client height is `height` plus their
    /// heights.
    pub height: f32,
    /// The palette this frame was built for: every color a painter needs is
    /// resolved from it by [`Role`], never hardcoded in the backend.
    pub palette: Palette,
    /// Visible lines, top to bottom.
    pub lines: Vec<LinePaint>,
    /// The find strip, when the find bar is open.
    pub find: Option<FindStrip>,
    /// The status line, when it is shown (it always is today).
    pub status: Option<StatusPaint>,
    /// The list overlay (quick open, the outline or the command palette),
    /// when it is open: drawn over the editor and the find strip, under the
    /// settings sheet.
    pub overlay: Option<OverlayPaint>,
    /// The settings sheet overlay, when it is open.
    pub sheet: Option<SheetPaint>,
}

impl PaintPlan {
    /// The caret rectangle of the frame, if it is visible.
    pub fn caret(&self) -> Option<Rect> {
        self.lines.iter().find_map(|line| line.caret)
    }

    /// The color of one run style in this frame's palette.
    pub fn style_color(&self, style: Style) -> Color {
        self.palette.color(style.role())
    }

    /// The color of a find-match span in this frame's palette.
    pub fn hit_color(&self, active: bool) -> Color {
        if active {
            self.palette.find_active
        } else {
            self.palette.find_hit
        }
    }
}

/// A drawing backend for a [`PaintPlan`].
pub trait Painter {
    /// Draw one frame.
    fn paint(&mut self, plan: &PaintPlan);
}

/// The top of a text cell whose baseline must land on `line_y + baseline`.
///
/// A GDI `TextOutW` positions a run by the top of its character cell, while a
/// [`LinePaint`] carries the line's baseline. For the font that measured the
/// line the two agree (the cell top is the line top); a style or fallback font
/// with a different ascent is shifted so its baseline still lands on the
/// line's, which keeps mixed-font lines on one baseline.
pub fn baseline_top(line_y: f32, baseline: f32, font_ascent: f32) -> f32 {
    line_y + baseline - font_ascent
}

/// `pixels` scaled from the 96 DPI design size to `dpi`.
///
/// Rounds to nearest like Win32 `MulDiv` (halves away from zero); negative
/// values - a font height - scale by magnitude so the sign is preserved.
pub fn scale_for_dpi(pixels: i32, dpi: u32) -> i32 {
    let scaled = i64::from(pixels) * i64::from(dpi);
    let magnitude = (scaled.abs() + 48) / 96;
    let magnitude = i32::try_from(magnitude).unwrap_or(i32::MAX);
    if scaled < 0 {
        -magnitude
    } else {
        magnitude
    }
}

/// A font's line height as a usable pixel extent.
///
/// A failed or degenerate `GetTextMetricsW` reports 0 (or garbage): clamping
/// to at least one pixel keeps a caret line instead of collapsing the editor to
/// zero height.
pub fn guarded_height(height: i32) -> f32 {
    if height > 0 {
        height as f32
    } else {
        1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_set_maps_every_style_bit() {
        assert_eq!(Style::from_set(StyleSet::EMPTY), Style::PLAIN);
        assert_eq!(
            Style::from_set(
                StyleSet::EMPHASIS
                    | StyleSet::STRONG
                    | StyleSet::STRIKETHROUGH
                    | StyleSet::CODE
                    | StyleSet::LINK
                    | StyleSet::MARKER
            ),
            Style::Text {
                emphasis: true,
                strong: true,
                strikethrough: true,
                code: true,
                link: true,
                marker: true,
            }
        );
        // Autolinks paint like links.
        assert_eq!(
            Style::from_set(StyleSet::AUTOLINK),
            Style::Text {
                emphasis: false,
                strong: false,
                strikethrough: false,
                code: false,
                link: true,
                marker: false,
            }
        );
        // One bit at a time, so no bit is confused with another.
        for (bit, style) in [
            (StyleSet::EMPHASIS, "emphasis"),
            (StyleSet::STRONG, "strong"),
            (StyleSet::STRIKETHROUGH, "strikethrough"),
            (StyleSet::CODE, "code"),
            (StyleSet::LINK, "link"),
            (StyleSet::MARKER, "marker"),
        ] {
            let mapped = Style::from_set(bit);
            let set: Vec<&str> = match mapped {
                Style::Text {
                    emphasis,
                    strong,
                    strikethrough,
                    code,
                    link,
                    marker,
                } => [
                    (emphasis, "emphasis"),
                    (strong, "strong"),
                    (strikethrough, "strikethrough"),
                    (code, "code"),
                    (link, "link"),
                    (marker, "marker"),
                ]
                .iter()
                .filter(|(on, _)| *on)
                .map(|(_, name)| *name)
                .collect(),
                Style::Widget | Style::Composition => Vec::new(),
            };
            assert_eq!(set, [style], "bit {style}");
        }
    }

    #[test]
    fn baseline_top_puts_the_baseline_on_the_line() {
        // The measuring font: the cell top is the line top.
        assert_eq!(baseline_top(40.0, 15.0, 15.0), 40.0);
        // A shorter font moves down so its baseline still lands at 55.
        assert_eq!(baseline_top(40.0, 15.0, 12.0), 43.0);
        // A taller one moves up.
        assert_eq!(baseline_top(40.0, 15.0, 18.0), 37.0);
    }

    #[test]
    fn scale_for_dpi_rounds_like_muldiv() {
        assert_eq!(scale_for_dpi(16, 96), 16);
        assert_eq!(scale_for_dpi(16, 120), 20);
        assert_eq!(scale_for_dpi(16, 144), 24);
        assert_eq!(scale_for_dpi(16, 192), 32);
        // Font heights are negative: the sign survives scaling.
        assert_eq!(scale_for_dpi(-16, 144), -24);
        // Rounding to nearest, halves away from zero (MulDiv semantics).
        assert_eq!(scale_for_dpi(1, 100), 1);
        assert_eq!(scale_for_dpi(1, 168), 2);
        assert_eq!(scale_for_dpi(0, 168), 0);
    }

    #[test]
    fn guarded_height_never_collapses() {
        assert_eq!(guarded_height(20), 20.0);
        assert_eq!(guarded_height(0), 1.0);
        assert_eq!(guarded_height(-3), 1.0);
    }

    #[test]
    fn contrast_ratio_matches_wcag_anchors() {
        // The two extremes: black on white is the maximum 21:1.
        let ratio = Color::BLACK.contrast_ratio(Color::WHITE);
        assert!((ratio - 21.0).abs() < 0.01, "{ratio}");
        assert_eq!(Color::WHITE.contrast_ratio(Color::WHITE), 1.0);
        // Symmetric.
        assert_eq!(
            Color::BLACK.contrast_ratio(Color::WHITE),
            Color::WHITE.contrast_ratio(Color::BLACK)
        );
        // The known luminance of pure primaries at full intensity.
        assert!((Color::rgb(255, 0, 0).relative_luminance() - 0.2126).abs() < 1e-4);
        assert!((Color::rgb(0, 255, 0).relative_luminance() - 0.7152).abs() < 1e-4);
        assert!((Color::rgb(0, 0, 255).relative_luminance() - 0.0722).abs() < 1e-4);
    }

    #[test]
    fn every_style_maps_to_a_role() {
        use crate::theme::{Palette, Role};
        // Total over the style space: plain, each bit alone, combinations,
        // widget and composition.
        let mut styles = vec![Style::PLAIN, Style::Widget, Style::Composition];
        for bit in [
            StyleSet::EMPHASIS,
            StyleSet::STRONG,
            StyleSet::STRIKETHROUGH,
            StyleSet::CODE,
            StyleSet::LINK,
            StyleSet::MARKER,
        ] {
            styles.push(Style::from_set(bit));
        }
        styles.push(Style::from_set(StyleSet::CODE | StyleSet::LINK));
        styles.push(Style::from_set(
            StyleSet::MARKER | StyleSet::LINK | StyleSet::CODE,
        ));
        let palette = Palette::LIGHT;
        for style in styles {
            let role = style.role();
            // Every role is one the palette defines.
            assert!(Role::ALL.contains(&role), "{style:?} -> {role:?}");
            assert_eq!(palette.style_color(style), palette.color(role));
        }
        assert_eq!(Style::PLAIN.role(), Role::Text);
        assert_eq!(Style::Composition.role(), Role::Composition);
        assert_eq!(Style::Widget.role(), Role::Widget);
    }
}
