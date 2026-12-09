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

/// Everything one frame draws.
#[derive(Debug, Clone, PartialEq)]
pub struct PaintPlan {
    /// Editor width in pixels.
    pub width: f32,
    /// Editor viewport height in pixels. The find strip, when present, sits
    /// directly below it, so the full client height is `height + strip.height`.
    pub height: f32,
    /// Visible lines, top to bottom.
    pub lines: Vec<LinePaint>,
    /// The find strip, when the find bar is open.
    pub find: Option<FindStrip>,
}

impl PaintPlan {
    /// The caret rectangle of the frame, if it is visible.
    pub fn caret(&self) -> Option<Rect> {
        self.lines.iter().find_map(|line| line.caret)
    }
}

/// A drawing backend for a [`PaintPlan`].
pub trait Painter {
    /// Draw one frame.
    fn paint(&mut self, plan: &PaintPlan);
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
}
