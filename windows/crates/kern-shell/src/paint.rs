//! The paint plan: one frame's drawable content, independent of the drawing
//! API.
//!
//! [`App::paint_plan`](crate::App::paint_plan) builds a [`PaintPlan`] from the
//! editor layout and viewport; a [`Painter`] backend (GDI on Windows, a
//! recording painter in tests) consumes it. Coordinates are window pixels with
//! the origin at the top-left of the client area, already scrolled.

use kern_core::StyleSet;
use kern_layout::ShapeStyle;
use kern_view::Rect;

use crate::app::FindField;
use crate::image::DecodedImage;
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

    /// Linear interpolation of the sRGB channels for tinted UI surfaces.
    pub fn mix(self, other: Self, amount: u8) -> Self {
        let a = u16::from(amount);
        let blend = |x, y| ((u16::from(x) * (255 - a) + u16::from(y) * a + 127) / 255) as u8;
        Self::rgb(
            blend(self.r, other.r),
            blend(self.g, other.g),
            blend(self.b, other.b),
        )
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
    /// Color of a token in a fenced code listing. Glyph shaping stays monospaced.
    Syntax(Role),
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
    /// Normalized math text (`$...$` rendered as Unicode, never raw LaTeX).
    Math {
        /// Display math (`$$...$$`): the formula owns its block lines.
        display: bool,
    },
    /// A label of a rendered Mermaid diagram: a node label or an edge label.
    DiagramLabel {
        /// Whether this is an edge label (as opposed to a node label).
        edge: bool,
    },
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
    ///
    /// Math keeps its own kind (a renderer draws it as normalized text with the
    /// math role) unless it is revealed Markdown syntax, which always wins.
    pub fn from_set(set: StyleSet) -> Self {
        let text = Self::Text {
            emphasis: set.contains(StyleSet::EMPHASIS),
            strong: set.contains(StyleSet::STRONG),
            strikethrough: set.contains(StyleSet::STRIKETHROUGH),
            code: set.contains(StyleSet::CODE),
            link: set.contains(StyleSet::LINK) || set.contains(StyleSet::AUTOLINK),
            marker: set.contains(StyleSet::MARKER),
        };
        if set.contains(StyleSet::MATH) && !set.contains(StyleSet::MARKER) {
            Self::Math {
                display: set.contains(StyleSet::MATH_BLOCK),
            }
        } else {
            text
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
            Style::Math { .. } => Role::Math,
            Style::Syntax(role) => role,
            Style::DiagramLabel { edge: true } => Role::DiagramEdgeText,
            Style::DiagramLabel { edge: false } => Role::DiagramNodeText,
            Style::Text { marker: true, .. } => Role::Marker,
            Style::Text { code: true, .. } => Role::Code,
            Style::Text { link: true, .. } => Role::Link,
            Style::Text {
                strikethrough: true,
                ..
            } => Role::Marker,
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
    /// The shaping style the layout measured this run with: the block's base
    /// style (a heading is bold, a code block monospace) unioned with the
    /// entry's inline style. A painter shapes the run with exactly this, so
    /// glyphs and the measured caret/selection geometry share one advance
    /// sequence.
    pub shape: ShapeStyle,
}

/// One horizontal span of the selection highlight on a line.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SelectionSpan {
    /// Left edge in window pixels.
    pub x: f32,
    /// Width in pixels (never negative).
    pub width: f32,
}

/// One decoded image drawn on a line.
///
/// Widgets are atomic in the display map (one `U+FFFC` unit), so the image
/// owns one rectangle of the line: its cell's x and advance from the layout's
/// caret stops, and its height from the same `widget_size` that reserved the
/// line height. A widget whose image is missing or broken is not here: it is
/// a [`TextRun`] with the placeholder text instead.
#[derive(Debug, Clone, PartialEq)]
pub struct ImagePaint {
    /// The cell rectangle in window pixels (already scrolled).
    pub rect: Rect,
    /// The resolved path or web address the pixels came from.
    pub source: String,
    /// The Markdown alt text of the widget.
    pub alt: String,
    /// The decoded and scaled pixels.
    pub image: std::rc::Rc<DecodedImage>,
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

/// The outline of one painted diagram node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DiagramShape {
    /// A rectangle (`A[text]`).
    Rectangle,
    /// A rounded rectangle (`A(text)`).
    Rounded,
    /// A diamond (`A{text}`).
    Diamond,
}

/// One node box of a painted diagram, in window pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct DiagramNodePaint {
    /// The box rectangle.
    pub rect: Rect,
    /// The outline to draw.
    pub shape: DiagramShape,
}

/// One routed edge of a painted diagram, in window pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct DiagramEdgePaint {
    /// The polyline: first point at the tail box, last at the head box.
    pub points: Vec<kern_layout::Point>,
    /// Whether the head end has an arrowhead.
    pub arrow: bool,
    /// Whether the stroke is dotted (`-.->`).
    pub dotted: bool,
    /// Whether the stroke is thick (`==>`).
    pub thick: bool,
}

/// One label line of a painted diagram.
#[derive(Debug, Clone, PartialEq)]
pub struct DiagramLabelPaint {
    /// Left edge in window pixels.
    pub x: f32,
    /// Top edge in window pixels (the text cell's top).
    pub y: f32,
    /// Measured advance in pixels.
    pub width: f32,
    /// The text to draw.
    pub text: String,
    /// Whether this is an edge label (as opposed to a node label).
    pub edge: bool,
    /// Use the editor's code face for the text renderer.
    pub mono: bool,
}

/// One Mermaid diagram painted on a line: its cell, node boxes, edges and
/// labels, in window pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct DiagramPaint {
    /// The widget cell the diagram was laid out for.
    pub rect: Rect,
    /// Node boxes, in diagram order.
    pub nodes: Vec<DiagramNodePaint>,
    /// Routed edges, in source order.
    pub edges: Vec<DiagramEdgePaint>,
    /// Every label line (node labels first, then edge labels).
    pub labels: Vec<DiagramLabelPaint>,
}

/// A visual replacement for hidden Markdown block syntax. Coordinates are
/// shared by the painter and mouse handler. Source offsets are document bytes.
#[derive(Debug, Clone, PartialEq)]
pub enum BlockPaint {
    /// An unordered bullet or an ordered list label.
    List {
        /// Right-aligned marker text.
        label: String,
        /// Right edge of the marker.
        right: f32,
    },
    /// A clickable task box.
    Task {
        /// Box in client pixels.
        rect: Rect,
        /// Byte of the space or x in the source.
        offset: usize,
        /// Current checked state.
        checked: bool,
    },
    /// A standalone display equation, with centered text on separate baselines.
    Equation(Rect),
    /// A shaded background behind a table header in syntax reveal mode.
    Panel(Rect),
    /// One horizontal slice of a continuous code or callout panel.
    Card {
        /// Visible band. A retained repaint clips to this row.
        rect: Rect,
        /// A callout has an accent and an icon. Otherwise this is code.
        callout: Option<kern_core::CalloutKind>,
        /// Round the top of the panel.
        first: bool,
        /// Round the bottom of the panel.
        last: bool,
    },
    /// Language label and the hit area for copying a code block.
    CodeHeader {
        /// Short language name taken from the opening fence.
        language: String,
        /// Bounds of the Copy action.
        copy: Rect,
        /// A successful clipboard write gives feedback for one second.
        copied: bool,
    },
    /// An editable row of a fitted table, including the short delimiter row.
    TableRow {
        /// Outside edges of the row.
        rect: Rect,
        /// Inner vertical rules relative to the line's text origin.
        dividers: std::rc::Rc<[f32]>,
        /// Shade the header separately.
        header: bool,
        /// The Markdown alignment row leaves a small gap under the header.
        divider: bool,
    },
    /// Local horizontal scroll bar beneath a wide table.
    TableBar {
        /// Full clickable band.
        track: Rect,
        /// Draggable portion.
        thumb: Rect,
    },
    /// One visual slice of a quote, including wrapped continuations.
    Quote {
        /// Vertical rule along the left margin, one per quote depth.
        bar: Rect,
        /// The outermost accent includes the tinted text background.
        fill: Option<Rect>,
    },
    /// A table divider or thematic rule.
    Rule(Rect),
}

/// One visible line of the plan.
#[derive(Debug, Clone, PartialEq)]
pub struct LinePaint {
    /// Horizontal clipping edges in client pixels for a scrolled table.
    pub clip: Option<(f32, f32)>,
    /// Flat layout line index.
    pub line: usize,
    /// Visible replacements for hidden block markers.
    pub markers: Vec<BlockPaint>,
    /// Left edge in window pixels (the layout's content inset): the origin
    /// tab stops and line-relative geometry are measured from.
    pub x: f32,
    /// Top edge in window pixels (already scrolled).
    pub y: f32,
    /// Line height in pixels.
    pub height: f32,
    /// Baseline offset from `y` in pixels.
    pub baseline: f32,
    /// Text runs, left to right.
    pub runs: Vec<TextRun>,
    /// Decoded images drawn on this line, left to right, over the text.
    pub images: Vec<ImagePaint>,
    /// Mermaid diagrams drawn on this line: their boxes, edges and labels.
    pub diagrams: Vec<DiagramPaint>,
    /// Find-match highlight spans in window pixels, drawn under the text.
    /// A match crossing a soft wrap has one span per line; the active match's
    /// spans carry `active` and are drawn over the selection.
    ///
    /// A match that lies only in hidden Markdown has zero display width and
    /// no span here: it is still counted and selectable, and the selection's
    /// caret reveal makes it visible on the next frame.
    pub hits: Vec<HitSpan>,
    /// Spelling underlines clipped to this visual line or table cell.
    pub spelling: Vec<SelectionSpan>,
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

#[cfg(any(windows, test))]
impl FindStrip {
    fn geometry(&self) -> (f32, f32, bool) {
        (self.y, self.height, self.replace_visible)
    }
}

/// The settings sheet overlay drawn over the editor and the find strip.
///
/// It is a pure overlay: the editor underneath keeps its layout and tiling,
/// the panel is just drawn on top of it (the Win32 host paints it last).
#[derive(Debug, Clone, PartialEq)]
pub struct SheetPaint {
    /// The panel rectangle in window pixels.
    pub rect: Rect,
    /// Header button. Uses the same client coordinates as the rows.
    pub done: Rect,
    /// One row per setting, top to bottom.
    pub rows: Vec<SheetRowPaint>,
    /// The hint line at the bottom of the panel.
    pub footer: String,
}

impl SheetPaint {
    pub(crate) fn hit(&self, x: f32, y: f32) -> Option<crate::settings_sheet::Hit> {
        use crate::settings_sheet::Hit;
        let inside = |rect: Rect| {
            x >= rect.x && x < rect.x + rect.width && y >= rect.y && y < rect.y + rect.height
        };
        if !inside(self.rect) {
            return None;
        }
        if inside(self.done) {
            return Some(Hit::Done);
        }
        let row = self.rows.iter().find(|r| y >= r.y && y < r.y + r.height)?;
        Some(if inside(row.previous) {
            Hit::Step(row.row, -1)
        } else if inside(row.next) {
            Hit::Step(row.row, 1)
        } else if x >= row.previous.x + row.previous.width && x < row.next.x {
            if row.row == SettingsRow::FontFamily {
                Hit::ChooseFont
            } else {
                Hit::Step(row.row, 1)
            }
        } else {
            Hit::Select(row.row)
        })
    }
}

/// Horizontal inset of a list overlay row's painted band from the panel
/// edges: the selection fill spans the row inset by this much, the text is
/// inset further. The hit test uses the same band, so a click can only land
/// where the row is painted.
pub const OVERLAY_ROW_INSET: f32 = 4.0;

/// Horizontal margin of the overlay text from the panel edges. The app elides
/// to the panel width minus twice this, and the painter draws at the same
/// inset.
pub const OVERLAY_TEXT_MARGIN: f32 = 8.0;

/// The generic list overlay (quick open, the outline or the command palette)
/// drawn over the editor and the find strip, below the settings sheet.
///
/// Like the sheet it is a pure overlay: the editor keeps its layout underneath.
/// Every text is already elided to the panel by the app, and every row carries
/// its window-space position, so a painter only fills and draws.
///
/// The same geometry is the mouse hit test ([`row_at`](Self::row_at),
/// [`is_inside_panel`](Self::is_inside_panel)): both compare the same
/// whole-pixel rectangles ([`panel_rect`](Self::panel_rect),
/// [`row_rect`](Self::row_rect)) the painter draws with.
#[derive(Debug, Clone, PartialEq)]
pub struct OverlayPaint {
    /// Space from the painted panel edge to the start of its contents.
    pub text_margin: f32,
    /// Width reserved for the prompt and the row selection indicator.
    pub marker_width: f32,
    /// The panel rectangle in window pixels.
    pub rect: Rect,
    /// The query row's top edge in window pixels.
    pub query_y: f32,
    /// Height of the query row: the first list slot starts at
    /// `query_y + header_height`.
    pub header_height: f32,
    /// The query text (elided to the panel, marker and count included).
    pub query: String,
    /// Cell occupied by the provisional suffix of the displayed query.
    pub preedit: Option<Rect>,
    /// The count text, right-aligned on the query row: `filtered/total`.
    ///
    /// Formatted once here so the painter and the plan cannot disagree about
    /// what is drawn.
    pub count: String,
    /// How many items match the query.
    pub filtered_count: usize,
    /// How many items the overlay holds in total.
    pub total_count: usize,
    /// The filtered position of `rows[0]`: the window is scrolled to it.
    pub window_start: usize,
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

impl OverlayRowPaint {
    /// This row's hit rectangle for a panel: the painted selection band - the
    /// panel inset by [`OVERLAY_ROW_INSET`] horizontally and the row's own
    /// vertical band - snapped to whole pixels exactly like the painter.
    ///
    /// The band is exactly what the painter fills for a selected row, so a
    /// click resolves against the drawn geometry, not a float approximation
    /// of it.
    pub fn rect(&self, panel: Rect) -> Rect {
        let left = (panel.x + OVERLAY_ROW_INSET).round();
        let right = (panel.right() - OVERLAY_ROW_INSET).round();
        let top = self.y.round();
        let bottom = (self.y + self.height).round();
        Rect::new(left, top, (right - left).max(0.0), (bottom - top).max(0.0))
    }
}

impl OverlayPaint {
    /// The panel rectangle snapped to whole pixels: the painter's frame and
    /// clip, and the hit test's outer bound.
    ///
    /// GDI addresses device pixels as integers, so the paint plan is the one
    /// place that rounds: the painter casts these numbers and the hit test
    /// compares them, and the two cannot disagree.
    pub fn panel_rect(&self) -> Rect {
        let left = self.rect.x.round();
        let top = self.rect.y.round();
        let right = self.rect.right().round();
        let bottom = self.rect.bottom().round();
        Rect::new(left, top, (right - left).max(0.0), (bottom - top).max(0.0))
    }

    /// Whether a client point is inside the painted panel.
    ///
    /// The right and bottom edges are exclusive, like a Win32 `RECT`; a
    /// non-finite coordinate is never inside.
    pub fn is_inside_panel(&self, x: f32, y: f32) -> bool {
        let panel = self.panel_rect();
        x >= panel.x && x < panel.right() && y >= panel.y && y < panel.bottom()
    }

    /// The rectangle of the `offset`-th painted row, or `None` when the window
    /// has fewer rows.
    pub fn row_rect(&self, offset: usize) -> Option<Rect> {
        self.rows.get(offset).map(|row| row.rect(self.panel_rect()))
    }

    /// The filtered position of the row under a client point, or `None` on the
    /// query row, the footer, the empty-message slot or outside the painted
    /// row bands.
    ///
    /// The position is in the filtered order (what `move_by` and `select`
    /// take): the visible offset plus [`window_start`](Self::window_start).
    pub fn row_at(&self, x: f32, y: f32) -> Option<usize> {
        if !self.is_inside_panel(x, y) {
            return None;
        }
        let panel = self.panel_rect();
        self.rows
            .iter()
            .position(|row| {
                let rect = row.rect(panel);
                x >= rect.x && x < rect.right() && y >= rect.y && y < rect.bottom()
            })
            .map(|offset| self.window_start + offset)
    }

    /// The painted offset of a filtered position, when it is in the window.
    pub fn offset_of(&self, position: usize) -> Option<usize> {
        position
            .checked_sub(self.window_start)
            .filter(|offset| *offset < self.rows.len())
    }
}

/// One row of the settings sheet: a label, its current value and whether it is
/// the selected row.
#[derive(Debug, Clone, PartialEq)]
pub struct SheetRowPaint {
    /// Which setting this row is.
    pub row: SettingsRow,
    /// Previous value button.
    pub previous: Rect,
    /// Next value button.
    pub next: Rect,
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

/// How much of the retained back buffer to redraw. A changed line includes
/// its neighbors at pixel boundaries, and the status bar is always refreshed
/// on a partial redraw. A resize, an overlay or a geometry change invalidates
/// the whole buffer.
#[cfg(any(windows, test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Redraw {
    Full,
    Band(i32, i32),
    Reuse,
}

#[cfg(any(windows, test))]
impl LinePaint {
    /// Both neighbors own the same rounded boundary. Rounding a row
    /// outward would repaint a sliver of its neighbor in GDI while
    /// DirectWrite blends that neighbor's entire glyph run a second time.
    pub(crate) fn pixel_band(&self) -> (i32, i32) {
        (self.y.round() as i32, (self.y + self.height).round() as i32)
    }
}

#[cfg(any(windows, test))]
impl PaintPlan {
    /// Rounded outer bounds including both bottom strips. A pending resize
    /// can expose more background than the most recent layout covers.
    pub(crate) fn pixel_size(&self) -> (i32, i32) {
        let extent = |value: f32| {
            if value.is_finite() {
                value.max(0.0).ceil() as i32
            } else {
                0
            }
        };
        let height = self.height.max(0.0)
            + self.find.as_ref().map_or(0.0, |find| find.height.max(0.0))
            + self
                .status
                .as_ref()
                .map_or(0.0, |status| status.rect.height.max(0.0));
        (extent(self.width), extent(height))
    }

    pub(crate) fn redraw_from(&self, old: &Self) -> Redraw {
        if self.width != old.width
            || self.height != old.height
            || self.palette != old.palette
            || self.find.as_ref().map(FindStrip::geometry)
                != old.find.as_ref().map(FindStrip::geometry)
            || self.overlay.is_some()
            || old.overlay.is_some()
            || self.sheet.is_some()
            || old.sheet.is_some()
            || self.status.as_ref().map(|s| s.rect) != old.status.as_ref().map(|s| s.rect)
            || self.lines.len() != old.lines.len()
        {
            return Redraw::Full;
        }
        let mut first = i32::MAX;
        let mut last = i32::MIN;
        for (line, previous) in self.lines.iter().zip(&old.lines) {
            if line.y != previous.y || line.height != previous.height {
                return Redraw::Full;
            }
            if line != previous {
                let (top, bottom) = line.pixel_band();
                first = first.min(top);
                last = last.max(bottom);
            }
        }
        if first < last {
            // A wrapped row has a background and several text baselines.
            // The GDI fill can cover all its cells, even if only one changed.
            for line in &self.lines {
                if matches!(line.markers.first(), Some(BlockPaint::TableRow { .. })) {
                    let (top, bottom) = line.pixel_band();
                    if bottom > first && top < last {
                        first = first.min(top);
                        last = last.max(bottom);
                    }
                }
            }
            Redraw::Band(first.max(0), last)
        } else if self.status != old.status || self.find != old.find {
            Redraw::Band(0, 0)
        } else {
            Redraw::Reuse
        }
    }
}

impl PaintPlan {
    /// The caret rectangle of the frame, if it is visible.
    pub fn caret(&self) -> Option<Rect> {
        self.lines.iter().find_map(|line| line.caret)
    }

    /// The color of one run style in this frame's palette.
    pub fn style_color(&self, style: Style) -> Color {
        self.palette.style_color(style)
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
    fn damage_covers_old_and_new_caret_and_rejects_stale_frames() {
        use kern_view::MockMetrics;
        let mut app = crate::App::from_text(
            MockMetrics::monospace(),
            "one\n\ntwo\n\nthree\n\nfour",
            520.,
            400.,
        );
        app.handle(crate::Event::Focus(true));
        let before = app.paint_plan();
        assert_eq!(before.pixel_size(), (520, 400));
        assert_eq!(before.redraw_from(&before), Redraw::Reuse);
        let mut next = before.clone();
        next.lines[2].caret = next.lines[0].caret.take();
        assert_eq!(
            next.redraw_from(&before),
            Redraw::Band(0, next.lines[2].pixel_band().1)
        );
        next.lines[0].y -= 1.;
        assert_eq!(next.redraw_from(&before), Redraw::Full);
        let mut status = before.clone();
        status.status.as_mut().unwrap().items.clear();
        assert_eq!(status.redraw_from(&before), Redraw::Band(0, 0));
        app.handle(crate::Event::FindOpen);
        let open = app.paint_plan();
        assert_eq!(open.pixel_size(), before.pixel_size());
        assert_eq!(open.redraw_from(&before), Redraw::Full);
        assert_eq!(open.redraw_from(&open), Redraw::Reuse);
        let mut count = open.clone();
        count.find.as_mut().unwrap().status = Some("Searching…".to_owned());
        assert_eq!(count.redraw_from(&open), Redraw::Band(0, 0));
        count.lines[1].runs.clear();
        assert_eq!(
            count.redraw_from(&open),
            Redraw::Band(count.lines[1].pixel_band().0, count.lines[1].pixel_band().1)
        );
        app.handle(crate::Event::FindToggleReplace);
        assert_eq!(app.paint_plan().redraw_from(&open), Redraw::Full);
        assert_eq!(app.paint_plan().pixel_size(), before.pixel_size());
    }

    #[test]
    fn fractional_lines_do_not_borrow_pixels_from_either_neighbor() {
        use kern_view::MockMetrics;
        let app =
            crate::App::from_text(MockMetrics::monospace(), "one\n\ntwo\n\nthree", 520., 400.);
        let mut frame = app.paint_plan();
        for (i, l) in frame.lines.iter_mut().enumerate() {
            l.y = 25.375 * i as f32;
            l.height = 25.375;
        }
        let mut next = frame.clone();
        next.lines[1].runs.clear();
        assert_eq!(next.redraw_from(&frame), Redraw::Band(25, 51));
        assert_eq!(next.lines[0].pixel_band().1, 25);
        assert_eq!(next.lines[2].pixel_band().0, 51);
    }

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
                Style::Widget | Style::Composition | Style::Math { .. } => Vec::new(),
                Style::DiagramLabel { .. } | Style::Syntax(_) => Vec::new(),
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

    /// An overlay paint with 20px rows at `ys` (a gap between them when they
    /// are not contiguous) and a known window start.
    fn sample_overlay(ys: &[f32], window_start: usize) -> OverlayPaint {
        OverlayPaint {
            rect: Rect::new(100.0, 50.0, 200.0, 120.0),
            text_margin: OVERLAY_TEXT_MARGIN,
            marker_width: 16.,
            query_y: 60.0,
            header_height: 22.0,
            query: "q".into(),
            preedit: None,
            count: "3/3".into(),
            filtered_count: 3,
            total_count: 3,
            window_start,
            rows: ys
                .iter()
                .enumerate()
                .map(|(offset, y)| OverlayRowPaint {
                    label: format!("row-{offset}"),
                    detail: None,
                    selected: offset == 0,
                    y: *y,
                    height: 20.0,
                })
                .collect(),
            empty_message: None,
            footer_y: 160.0,
            footer: "footer".into(),
        }
    }

    #[test]
    fn the_panel_hit_test_uses_the_painted_rect_edges() {
        let paint = sample_overlay(&[80.0, 105.0, 130.0], 7);
        // Inside, including the top-left corner.
        assert!(paint.is_inside_panel(100.0, 50.0));
        assert!(paint.is_inside_panel(150.0, 100.0));
        assert!(paint.is_inside_panel(299.9, 169.9));
        // The right and bottom edges are exclusive, like a RECT.
        assert!(!paint.is_inside_panel(300.0, 100.0));
        assert!(!paint.is_inside_panel(150.0, 170.0));
        assert!(!paint.is_inside_panel(99.9, 100.0));
        assert!(!paint.is_inside_panel(150.0, 49.9));
        // Non-finite coordinates are never inside.
        assert!(!paint.is_inside_panel(f32::NAN, 100.0));
        assert!(!paint.is_inside_panel(150.0, f32::INFINITY));
    }

    #[test]
    fn row_at_returns_the_filtered_position_of_the_painted_row() {
        // The window starts at filtered position 7: the first painted row is
        // 7, not 0.
        let paint = sample_overlay(&[80.0, 105.0, 130.0], 7);
        assert_eq!(paint.row_at(150.0, 80.0), Some(7));
        assert_eq!(paint.row_at(150.0, 99.9), Some(7));
        assert_eq!(paint.row_at(150.0, 105.0), Some(8));
        assert_eq!(paint.row_at(150.0, 149.9), Some(9));
        // A gap between rows, the query row, the footer and the edges are not
        // rows.
        assert_eq!(paint.row_at(150.0, 102.0), None);
        assert_eq!(paint.row_at(150.0, 60.0), None);
        assert_eq!(paint.row_at(150.0, 160.0), None);
        assert_eq!(paint.row_at(99.0, 80.0), None);
        assert_eq!(paint.row_at(150.0, 150.0), None);
        // Inside the panel but in the row band's horizontal inset: not a row.
        assert_eq!(paint.row_at(101.0, 80.0), None);
        // No rows painted (no matches): nothing to hit.
        let empty = sample_overlay(&[], 0);
        assert_eq!(empty.row_at(150.0, 80.0), None);
    }

    #[test]
    fn row_rects_and_offsets_agree_with_the_rows() {
        let paint = sample_overlay(&[80.0, 105.0], 7);
        assert_eq!(paint.row_rect(0), Some(Rect::new(104.0, 80.0, 192.0, 20.0)));
        assert_eq!(
            paint.row_rect(1),
            Some(Rect::new(104.0, 105.0, 192.0, 20.0))
        );
        assert_eq!(paint.row_rect(2), None);
        // The inverse of row_at: an offset is in the window exactly when its
        // filtered position is.
        assert_eq!(paint.offset_of(7), Some(0));
        assert_eq!(paint.offset_of(8), Some(1));
        assert_eq!(paint.offset_of(6), None);
        assert_eq!(paint.offset_of(9), None);
        for offset in 0..paint.rows.len() {
            let rect = paint.row_rect(offset).unwrap();
            assert_eq!(
                paint.row_at(rect.x + rect.width / 2.0, rect.y + rect.height / 2.0),
                Some(paint.window_start + offset)
            );
        }
    }

    #[test]
    fn rounded_geometry_is_the_single_source_for_paint_and_hit_testing() {
        // A fractional panel origin (a centered overlay in an odd-sized
        // window) and a fractional row height (DirectWrite metrics): the plan
        // rounds once and the painter and the hit test consume the same
        // whole-pixel band.
        let mut paint = sample_overlay(&[80.4], 0);
        paint.rect = Rect::new(100.4, 50.4, 200.3, 120.3);
        paint.rows[0].height = 20.2;
        let panel = paint.panel_rect();
        assert_eq!(panel, Rect::new(100.0, 50.0, 201.0, 121.0));
        let band = paint.row_rect(0).unwrap();
        assert_eq!(band, Rect::new(104.0, 80.0, 193.0, 21.0));

        // The hit test agrees with the rounded band at every edge, including
        // the half pixel the float geometry would have disagreed on.
        assert!(paint.is_inside_panel(100.0, 50.0));
        assert!(paint.is_inside_panel(300.9, 170.9));
        assert!(!paint.is_inside_panel(301.0, 100.0));
        assert!(!paint.is_inside_panel(100.0, 171.0));
        assert_eq!(paint.row_at(104.0, 80.0), Some(0));
        assert_eq!(paint.row_at(103.9, 80.0), None);
        assert_eq!(paint.row_at(296.9, 100.9), Some(0));
        assert_eq!(paint.row_at(297.0, 100.0), None);
        assert_eq!(paint.row_at(104.0, 101.0), None);
    }

    #[test]
    fn every_style_maps_to_a_role() {
        use crate::theme::{Palette, Role};
        // Total over the style space: plain, each bit alone, combinations,
        // widget and composition.
        let mut styles = vec![
            Style::PLAIN,
            Style::Widget,
            Style::Composition,
            Style::DiagramLabel { edge: false },
            Style::DiagramLabel { edge: true },
        ];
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
        assert_eq!(
            Style::DiagramLabel { edge: false }.role(),
            Role::DiagramNodeText
        );
        assert_eq!(
            Style::DiagramLabel { edge: true }.role(),
            Role::DiagramEdgeText
        );
    }
}
