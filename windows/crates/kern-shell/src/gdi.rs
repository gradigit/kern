//! GDI text metrics and painting: the M0 renderer.
//!
//! One monospace font family (Consolas, scaled by the window DPI) backs both
//! measurement ([`GdiMetrics`] implements [`TextMetrics`]) and drawing
//! ([`GdiPainter`] consumes a [`PaintPlan`]). The family owns one `HFONT` per
//! style variant (regular, bold, italic, bold-italic) and a private memory DC
//! with the regular one selected for measurement; painting selects the same
//! `HFONT`s into the paint DC the host provides, so a run is measured and
//! drawn with one font object per variant. Measurement is regular-only (the
//! [`TextMetrics`] seam carries no style): the variants are assumed
//! cell-compatible in the monospace family until a Windows probe says
//! otherwise.
//!
//! Everything here is Win32 glue: the layout, wrapping and paint plan it
//! draws are decided by the platform-neutral layers and tested there.

use std::rc::Rc;

use kern_core::WidgetKind;
use kern_view::TextMetrics;

use windows_sys::Win32::Foundation::{COLORREF, HWND, RECT, SIZE};
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateFontW, CreateSolidBrush, DeleteDC, DeleteObject, FillRect, GetDC,
    GetTextExtentPoint32W, GetTextMetricsW, IntersectClipRect, ReleaseDC, RestoreDC, SaveDC,
    SelectObject, SetBkMode, SetTextColor, TextOutW, CLEARTYPE_QUALITY, DEFAULT_CHARSET, FF_MODERN,
    FW_BOLD, FW_NORMAL, HBRUSH, HDC, HFONT, HGDIOBJ, TEXTMETRICW, TMPF_FIXED_PITCH, TRANSPARENT,
};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;

use crate::app::FindField;
use crate::paint::{baseline_top, guarded_height, scale_for_dpi, Color, PaintPlan, Painter, Style};

/// Nominal font height in pixels at 96 DPI.
const FONT_HEIGHT: i32 = 16;

/// One font variant a run style can select.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Variant {
    Regular,
    Bold,
    Italic,
    BoldItalic,
}

impl Variant {
    /// Every variant, regular first.
    const ALL: [Variant; 4] = [
        Variant::Regular,
        Variant::Bold,
        Variant::Italic,
        Variant::BoldItalic,
    ];

    /// Index into a font's per-variant arrays.
    fn index(self) -> usize {
        match self {
            Variant::Regular => 0,
            Variant::Bold => 1,
            Variant::Italic => 2,
            Variant::BoldItalic => 3,
        }
    }

    /// The variant a run style paints with.
    fn from_style(style: Style) -> Variant {
        match style {
            Style::Text {
                emphasis, strong, ..
            } => match (strong, emphasis) {
                (true, true) => Variant::BoldItalic,
                (true, false) => Variant::Bold,
                (false, true) => Variant::Italic,
                (false, false) => Variant::Regular,
            },
            Style::Widget | Style::Composition => Variant::Regular,
        }
    }
}

/// The GDI objects a font family owns: the memory DC, one font per variant and
/// the text metrics measured once for each.
///
/// Shared through [`Rc`] so a [`GdiMetrics`] copy keeps the DC alive as long as
/// anything can measure with it. The same `HFONT`s are selected into the paint
/// DC by [`GdiPainter`], so a run is measured and drawn with one font object
/// per variant - never a family pick in one place and a different one in the
/// other.
struct FontInner {
    dc: HDC,
    previous: HGDIOBJ,
    variants: [HFONT; 4],
    /// `TEXTMETRICW` of each variant, measured once at creation (indexed by
    /// [`Variant::index`]).
    text_metrics: [TEXTMETRICW; 4],
}

impl std::fmt::Debug for FontInner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FontInner")
            .field("dc", &self.dc)
            .field("variants", &self.variants)
            .finish_non_exhaustive()
    }
}

impl Drop for FontInner {
    fn drop(&mut self) {
        // SAFETY: restores the DC's original object, then deletes what this
        // value created; nothing uses them afterwards.
        unsafe {
            SelectObject(self.dc, self.previous);
            for font in self.variants {
                if !font.is_null() {
                    DeleteObject(font);
                }
            }
            DeleteDC(self.dc);
        }
    }
}

/// The monospace font family and the memory DC it is measured on.
pub struct GdiFont {
    inner: Rc<FontInner>,
}

impl GdiFont {
    /// Create the font family for `window`, scaled to its DPI.
    ///
    /// Returns `None` when GDI cannot create the DC or the fonts; the caller
    /// decides how to report it.
    ///
    /// # Safety
    ///
    /// `window` must be a live window handle.
    pub unsafe fn new(window: HWND) -> Option<Self> {
        // SAFETY: the caller guarantees a live window; every object created
        // here is either owned by the returned value or deleted on failure.
        unsafe {
            let screen = GetDC(window);
            if screen.is_null() {
                return None;
            }
            let dc = CreateCompatibleDC(screen);
            ReleaseDC(window, screen);
            if dc.is_null() {
                return None;
            }
            let dpi = GetDpiForWindow(window).max(96);
            let height = -scale_for_dpi(FONT_HEIGHT, dpi);
            let mut variants: [HFONT; 4] = [std::ptr::null_mut(); 4];
            for variant in Variant::ALL {
                let (weight, italic) = match variant {
                    Variant::Regular => (FW_NORMAL as i32, 0),
                    Variant::Bold => (FW_BOLD as i32, 0),
                    Variant::Italic => (FW_NORMAL as i32, 1),
                    Variant::BoldItalic => (FW_BOLD as i32, 1),
                };
                let font = create_font(height, weight, italic);
                if font.is_null() {
                    for font in variants {
                        if !font.is_null() {
                            DeleteObject(font);
                        }
                    }
                    DeleteDC(dc);
                    return None;
                }
                variants[variant.index()] = font;
            }
            let previous = SelectObject(dc, variants[Variant::Regular.index()]);
            if previous.is_null() {
                for font in variants {
                    DeleteObject(font);
                }
                DeleteDC(dc);
                return None;
            }
            // Measure every variant once: painting needs each one's ascent to
            // put its baseline on the line's.
            let mut text_metrics: [TEXTMETRICW; 4] =
                std::array::from_fn(|_| TEXTMETRICW::default());
            for variant in Variant::ALL {
                SelectObject(dc, variants[variant.index()]);
                if GetTextMetricsW(dc, &mut text_metrics[variant.index()]) == 0 {
                    text_metrics[variant.index()] = TEXTMETRICW::default();
                }
            }
            SelectObject(dc, variants[Variant::Regular.index()]);
            Some(Self {
                inner: Rc::new(FontInner {
                    dc,
                    previous,
                    variants,
                    text_metrics,
                }),
            })
        }
    }

    /// The metrics measured with this font.
    pub fn metrics(&self) -> GdiMetrics {
        let text_metric = &self.inner.text_metrics[Variant::Regular.index()];
        let line_height = guarded_height(text_metric.tmHeight);
        GdiMetrics {
            font: Rc::clone(&self.inner),
            line_height,
            // Degenerate metrics (a failed GetTextMetricsW) must not give an
            // all-zero advance or a baseline above the line: keep both usable.
            ascent: if text_metric.tmAscent > 0 {
                (text_metric.tmAscent as f32).min(line_height)
            } else {
                line_height * 0.8
            },
            char_width: text_metric.tmAveCharWidth.max(1) as f32,
            // The ASCII fast path (advance == average char width) is only
            // sound for a genuinely fixed-pitch face; a substituted
            // proportional font falls back to per-char measurement.
            fixed_pitch: text_metric.tmPitchAndFamily & TMPF_FIXED_PITCH == 0,
        }
    }

    /// The regular font handle.
    pub fn handle(&self) -> HFONT {
        self.inner.variants[Variant::Regular.index()]
    }

    /// The font variant for a run style.
    fn handle_for(&self, style: Style) -> HFONT {
        self.inner.variants[Variant::from_style(style).index()]
    }

    /// Ascent in pixels of the font variant for a run style.
    fn ascent_for(&self, style: Style) -> f32 {
        self.inner.text_metrics[Variant::from_style(style).index()]
            .tmAscent
            .max(0) as f32
    }
}

/// Create one font variant; `0` when GDI fails.
///
/// # Safety
///
/// Calls GDI; no Rust-side preconditions.
unsafe fn create_font(height: i32, weight: i32, italic: u32) -> HFONT {
    let face = wide("Consolas");
    // SAFETY: `face` is a valid NUL-terminated wide string for the call.
    unsafe {
        CreateFontW(
            height,
            0,
            0,
            0,
            weight,
            italic,
            0,
            0,
            u32::from(DEFAULT_CHARSET),
            0,
            0,
            u32::from(CLEARTYPE_QUALITY),
            u32::from(FF_MODERN),
            face.as_ptr(),
        )
    }
}

/// [`TextMetrics`] over a GDI device context with a monospace font selected.
#[derive(Debug, Clone)]
pub struct GdiMetrics {
    /// Shared owner: the DC cannot be freed while a metrics copy exists.
    font: Rc<FontInner>,
    line_height: f32,
    ascent: f32,
    char_width: f32,
    /// The selected face is fixed pitch, so the average char width is the
    /// cell advance for ASCII.
    fixed_pitch: bool,
}

impl TextMetrics for GdiMetrics {
    fn advance(&self, ch: char) -> f32 {
        if ch.is_control() {
            // Layout handles tabs and controls itself, exactly like the mock.
            return 0.0;
        }
        if ch.is_ascii() && self.fixed_pitch {
            // Monospace face: the average width is the cell width, so the hot
            // path needs no GDI call.
            return self.char_width;
        }
        let mut units = [0u16; 2];
        let units = ch.encode_utf16(&mut units);
        let mut size = SIZE::default();
        // SAFETY: `units` is a live slice and the DC is kept alive by the
        // shared owner.
        unsafe {
            GetTextExtentPoint32W(self.font.dc, units.as_ptr(), units.len() as i32, &mut size);
        }
        size.cx as f32
    }

    fn widget_advance(&self, _widget: &WidgetKind) -> f32 {
        self.advance('\u{FFFC}').max(self.char_width * 2.0)
    }

    fn line_height(&self) -> f32 {
        self.line_height
    }

    fn ascent(&self) -> f32 {
        self.ascent
    }

    fn fingerprint(&self) -> Option<u64> {
        // The font allocation identity plus the measured geometry: two
        // metrics over different fonts can measure non-ASCII differently
        // even with the same average width.
        let mut hash = Rc::as_ptr(&self.font) as usize as u64;
        for bits in [self.line_height, self.ascent, self.char_width] {
            hash = hash
                .wrapping_mul(0x0000_0100_0000_01b3)
                .wrapping_add(u64::from(bits.to_bits()));
        }
        hash = hash
            .wrapping_mul(0x0000_0100_0000_01b3)
            .wrapping_add(u64::from(self.fixed_pitch));
        Some(hash)
    }
}

/// Colors of the M0 theme.
#[derive(Debug, Clone, Copy)]
pub struct Theme {
    /// Window background.
    pub background: COLORREF,
    /// Selection highlight behind text.
    pub selection: COLORREF,
    /// Plain text.
    pub text: COLORREF,
    /// Revealed Markdown syntax.
    pub marker: COLORREF,
    /// Link labels.
    pub link: COLORREF,
    /// Code spans.
    pub code: COLORREF,
    /// Widget placeholders.
    pub widget: COLORREF,
    /// The caret.
    pub caret: COLORREF,
    /// Inactive find-match highlights.
    pub find_hit: COLORREF,
    /// The active find match.
    pub find_active: COLORREF,
    /// The find strip background.
    pub find_bar: COLORREF,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            background: colorref(Color::WHITE),
            selection: colorref(Color::rgb(0x33, 0x99, 0xFF)),
            text: colorref(Color::rgb(30, 30, 30)),
            marker: colorref(Color::rgb(140, 140, 140)),
            link: colorref(Color::rgb(0, 102, 204)),
            code: colorref(Color::rgb(0, 128, 128)),
            widget: colorref(Color::rgb(120, 90, 160)),
            caret: colorref(Color::BLACK),
            find_hit: colorref(Color::rgb(255, 238, 140)),
            find_active: colorref(Color::rgb(255, 170, 60)),
            find_bar: colorref(Color::rgb(242, 242, 242)),
        }
    }
}

impl Theme {
    /// The color of one run style.
    pub fn style_color(&self, style: Style) -> COLORREF {
        match style {
            Style::Widget => self.widget,
            Style::Composition => self.text,
            Style::Text { marker: true, .. } => self.marker,
            Style::Text { link: true, .. } => self.link,
            Style::Text { code: true, .. } => self.code,
            Style::Text { .. } => self.text,
        }
    }
}

/// Convert an sRGB color to a Win32 `COLORREF` (`0x00BBGGRR`).
pub fn colorref(color: Color) -> COLORREF {
    u32::from(color.r) | (u32::from(color.g) << 8) | (u32::from(color.b) << 16)
}

/// Solid brushes reused across frames.
///
/// The theme is fixed for a host's lifetime, so the brushes are created once
/// with the window and deleted when it is destroyed - instead of one
/// `CreateSolidBrush`/`DeleteObject` pair per paint (plus one per caret).
pub struct GdiBrushes {
    background: HBRUSH,
    selection: HBRUSH,
    find_hit: HBRUSH,
    find_active: HBRUSH,
    find_bar: HBRUSH,
    composition: HBRUSH,
    caret: HBRUSH,
}

impl std::fmt::Debug for GdiBrushes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GdiBrushes").finish_non_exhaustive()
    }
}

impl GdiBrushes {
    /// The window background brush (the host fills exposed areas with it).
    pub fn background(&self) -> HBRUSH {
        self.background
    }

    /// Create every brush of `theme`; `None` when GDI cannot create one (a
    /// partial set is deleted, never leaked).
    pub fn new(theme: &Theme) -> Option<Self> {
        let colors = [
            theme.background,
            theme.selection,
            theme.find_hit,
            theme.find_active,
            theme.find_bar,
            // The composition underline uses the text color.
            theme.text,
            theme.caret,
        ];
        // SAFETY: plain GDI object creation/deletion on owned handles.
        unsafe {
            let mut brushes: [HBRUSH; 7] = [std::ptr::null_mut(); 7];
            for (brush, color) in brushes.iter_mut().zip(colors) {
                *brush = CreateSolidBrush(color);
                if brush.is_null() {
                    for brush in brushes {
                        if !brush.is_null() {
                            DeleteObject(brush);
                        }
                    }
                    return None;
                }
            }
            Some(Self {
                background: brushes[0],
                selection: brushes[1],
                find_hit: brushes[2],
                find_active: brushes[3],
                find_bar: brushes[4],
                composition: brushes[5],
                caret: brushes[6],
            })
        }
    }
}

impl Drop for GdiBrushes {
    fn drop(&mut self) {
        // SAFETY: deletes the brushes this value created; nothing uses them
        // afterwards.
        unsafe {
            for brush in [
                self.background,
                self.selection,
                self.find_hit,
                self.find_active,
                self.find_bar,
                self.composition,
                self.caret,
            ] {
                if !brush.is_null() {
                    DeleteObject(brush);
                }
            }
        }
    }
}

/// [`Painter`] over a GDI device context.
pub struct GdiPainter<'a> {
    dc: HDC,
    font: &'a GdiFont,
    theme: &'a Theme,
    brushes: &'a GdiBrushes,
}

impl<'a> GdiPainter<'a> {
    /// A painter drawing into `dc` with `font`, `theme` and the host's
    /// retained brushes.
    pub fn new(dc: HDC, font: &'a GdiFont, theme: &'a Theme, brushes: &'a GdiBrushes) -> Self {
        Self {
            dc,
            font,
            theme,
            brushes,
        }
    }
}

impl Painter for GdiPainter<'_> {
    fn paint(&mut self, plan: &PaintPlan) {
        // SAFETY: `dc` is a live device context for the duration of the call,
        // every GDI object used is owned by the painter's borrowed owners, and
        // the clip state is restored before returning.
        unsafe {
            // Everything stays inside the plan's extent (the editor viewport
            // plus the find strip): during a coalesced resize the plan still
            // describes the old size and must not draw over the frame.
            let width = if plan.width.is_finite() {
                plan.width.max(0.0).ceil() as i32
            } else {
                0
            };
            let height =
                plan.height.max(0.0) + plan.find.as_ref().map_or(0.0, |find| find.height.max(0.0));
            let height = if height.is_finite() {
                height.ceil() as i32
            } else {
                0
            };
            let saved = SaveDC(self.dc);
            if saved != 0 {
                IntersectClipRect(self.dc, 0, 0, width, height);
            }
            let full = RECT {
                left: 0,
                top: 0,
                right: width,
                bottom: height,
            };
            FillRect(self.dc, &full, self.brushes.background);

            let previous = SelectObject(self.dc, self.font.handle());
            let mut selected = self.font.handle();
            SetBkMode(self.dc, TRANSPARENT as i32);
            for line in &plan.lines {
                let y = line.y.round() as i32;
                // Inactive find matches sit under the selection.
                for hit in line.hits.iter().filter(|hit| !hit.active) {
                    if hit.width <= 0.0 {
                        continue;
                    }
                    let rect = RECT {
                        left: hit.x.round() as i32,
                        top: y,
                        right: (hit.x + hit.width).round() as i32,
                        bottom: (line.y + line.height).round() as i32,
                    };
                    FillRect(self.dc, &rect, self.brushes.find_hit);
                }
                for span in &line.selection {
                    if span.width <= 0.0 {
                        continue;
                    }
                    let rect = RECT {
                        left: span.x.round() as i32,
                        top: y,
                        right: (span.x + span.width).round() as i32,
                        bottom: (line.y + line.height).round() as i32,
                    };
                    FillRect(self.dc, &rect, self.brushes.selection);
                }
                // The active match is painted over the selection so its
                // stronger color stays visible (the selection covers it).
                for hit in line.hits.iter().filter(|hit| hit.active) {
                    if hit.width <= 0.0 {
                        continue;
                    }
                    let rect = RECT {
                        left: hit.x.round() as i32,
                        top: y,
                        right: (hit.x + hit.width).round() as i32,
                        bottom: (line.y + line.height).round() as i32,
                    };
                    FillRect(self.dc, &rect, self.brushes.find_active);
                }
                for run in line.runs.iter().chain(line.composition.iter()) {
                    // One variant per run: the same HFONT measures (its
                    // ascent places the baseline) and draws the run.
                    let font = self.font.handle_for(run.style);
                    if font != selected {
                        SelectObject(self.dc, font);
                        selected = font;
                    }
                    SetTextColor(self.dc, self.theme.style_color(run.style));
                    let draw_y = baseline_top(
                        line.y,
                        line.baseline,
                        self.font.ascent_for(run.style),
                    )
                    .round() as i32;
                    let units: Vec<u16> = run.text.encode_utf16().collect();
                    TextOutW(
                        self.dc,
                        run.x.round() as i32,
                        draw_y,
                        units.as_ptr(),
                        units.len() as i32,
                    );
                    if run.style == Style::Composition {
                        // Underline just below the baseline: the composition is
                        // an overlay, so it is drawn, not inserted.
                        let underline_y = y + line.baseline.round() as i32 + 1;
                        let rect = RECT {
                            left: run.x.round() as i32,
                            top: underline_y,
                            right: (run.x + run.width).round() as i32,
                            bottom: underline_y + 1,
                        };
                        FillRect(self.dc, &rect, self.brushes.composition);
                    }
                }
                if let Some(caret) = line.caret.filter(|_| line.caret_visible) {
                    let rect = RECT {
                        left: caret.x.round() as i32,
                        top: caret.y.round() as i32,
                        right: (caret.x + caret.width.max(1.0)).round() as i32,
                        bottom: (caret.y + caret.height).round() as i32,
                    };
                    FillRect(self.dc, &rect, self.brushes.caret);
                }
            }
            if let Some(strip) = &plan.find {
                let rect = RECT {
                    left: 0,
                    top: strip.y.round() as i32,
                    right: width,
                    bottom: (strip.y + strip.height).ceil() as i32,
                };
                FillRect(self.dc, &rect, self.brushes.find_bar);
                SelectObject(self.dc, self.font.handle());
                SetTextColor(self.dc, self.theme.text);
                let rows = if strip.replace_visible { 2.0 } else { 1.0 };
                let row_height = ((strip.height - 8.0) / rows).max(1.0);
                let top = strip.y.round() as i32 + 4;
                let right = plan.width.ceil() as i32 - 8;
                let marker = |field: FindField| {
                    if strip.field == Some(field) {
                        "> "
                    } else {
                        "  "
                    }
                };
                let query: String = strip.query.chars().take(80).collect();
                draw_text(
                    self.dc,
                    8,
                    top,
                    &format!("{}Find: {query}", marker(FindField::Query)),
                );
                let count = if strip.truncated {
                    format!("{}+", strip.match_count)
                } else {
                    strip.match_count.to_string()
                };
                let status = strip.status.clone().unwrap_or_else(|| {
                    if strip.query.is_empty() {
                        String::new()
                    } else if strip.match_count == 0 {
                        "No results".to_string()
                    } else {
                        match strip.active {
                            Some(index) => format!("{}/{}", index + 1, count),
                            None => format!("{count} matches"),
                        }
                    }
                });
                if !status.is_empty() {
                    draw_right(self.dc, right, top, &status);
                }
                if strip.replace_visible {
                    let row = top + row_height.round() as i32;
                    let replace: String = strip.replace.chars().take(80).collect();
                    draw_text(
                        self.dc,
                        8,
                        row,
                        &format!("{}Replace: {replace}", marker(FindField::Replace)),
                    );
                    draw_right(self.dc, right, row, "Alt+R one  Alt+A all");
                }
            }
            SelectObject(self.dc, previous);
            if saved != 0 {
                RestoreDC(self.dc, saved);
            }
        }
    }
}

/// Draw one line of `text` at (`x`, `y`) with the font and color already
/// selected into `dc`.
fn draw_text(dc: HDC, x: i32, y: i32, text: &str) {
    let units: Vec<u16> = text.encode_utf16().collect();
    // SAFETY: `dc` is the painter's live device context and `units` is a valid
    // slice for the duration of the call.
    unsafe {
        TextOutW(dc, x, y, units.as_ptr(), units.len() as i32);
    }
}

/// Draw `text` right-aligned, ending at `right`.
fn draw_right(dc: HDC, right: i32, y: i32, text: &str) {
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut size = SIZE::default();
    // SAFETY: as `draw_text`; `size` is a valid out pointer.
    unsafe {
        GetTextExtentPoint32W(dc, units.as_ptr(), units.len() as i32, &mut size);
        TextOutW(dc, right - size.cx, y, units.as_ptr(), units.len() as i32);
    }
}

/// A NUL-terminated UTF-16 string for the Win32 `W` APIs.
pub(crate) fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}
