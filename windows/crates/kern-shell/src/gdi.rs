//! GDI text metrics and painting: the M0 renderer.
//!
//! One monospace font family (Consolas, scaled by the window DPI) backs both
//! measurement ([`GdiMetrics`] implements [`TextMetrics`]) and drawing
//! ([`GdiPainter`] consumes a [`PaintPlan`]). The font is selected into a
//! private memory DC for measurement; painting selects regular/bold/italic
//! variants into the paint DC the host provides.
//!
//! Everything here is Win32 glue: the layout, wrapping and paint plan it
//! draws are decided by the platform-neutral layers and tested there.

use std::rc::Rc;

use kern_core::WidgetKind;
use kern_view::TextMetrics;

use windows_sys::Win32::Foundation::{COLORREF, HWND, RECT, SIZE};
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateFontW, CreateSolidBrush, DeleteDC, DeleteObject, FillRect, GetDC,
    GetTextExtentPoint32W, GetTextMetricsW, ReleaseDC, SelectObject, SetBkMode, SetTextColor,
    TextOutW, CLEARTYPE_QUALITY, DEFAULT_CHARSET, FF_MODERN, FW_BOLD, FW_NORMAL, HDC, HFONT,
    HGDIOBJ, TEXTMETRICW, TRANSPARENT,
};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;

use crate::app::FindField;
use crate::paint::{Color, PaintPlan, Painter, Style};

/// Nominal font height in pixels at 96 DPI.
const FONT_HEIGHT: i32 = 16;

/// The GDI objects a font family owns: the memory DC, the regular font
/// selected into it, and the bold/italic variants used for painting.
///
/// Shared through [`Rc`] so a [`GdiMetrics`] copy keeps the DC alive as long as
/// anything can measure with it.
struct FontInner {
    dc: HDC,
    regular: HFONT,
    bold: HFONT,
    italic: HFONT,
    previous: HGDIOBJ,
}

impl std::fmt::Debug for FontInner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FontInner")
            .field("dc", &self.dc)
            .field("regular", &self.regular)
            .field("bold", &self.bold)
            .field("italic", &self.italic)
            .finish_non_exhaustive()
    }
}

impl Drop for FontInner {
    fn drop(&mut self) {
        // SAFETY: restores the DC's original object, then deletes what this
        // value created; nothing uses them afterwards.
        unsafe {
            SelectObject(self.dc, self.previous);
            for font in [self.regular, self.bold, self.italic] {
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
            let dpi = GetDpiForWindow(window).max(96) as i32;
            let height = -(FONT_HEIGHT * dpi / 96);
            let regular = create_font(height, FW_NORMAL as i32, 0);
            let bold = create_font(height, FW_BOLD as i32, 0);
            let italic = create_font(height, FW_NORMAL as i32, 1);
            if regular.is_null() || bold.is_null() || italic.is_null() {
                for font in [regular, bold, italic] {
                    if !font.is_null() {
                        DeleteObject(font);
                    }
                }
                DeleteDC(dc);
                return None;
            }
            let previous = SelectObject(dc, regular);
            if previous.is_null() {
                for font in [regular, bold, italic] {
                    DeleteObject(font);
                }
                DeleteDC(dc);
                return None;
            }
            Some(Self {
                inner: Rc::new(FontInner {
                    dc,
                    regular,
                    bold,
                    italic,
                    previous,
                }),
            })
        }
    }

    /// The metrics measured with this font.
    pub fn metrics(&self) -> GdiMetrics {
        let mut text_metric: TEXTMETRICW = TEXTMETRICW::default();
        // SAFETY: the DC is alive for as long as the shared inner value is,
        // and `text_metric` is a valid out pointer.
        unsafe {
            GetTextMetricsW(self.inner.dc, &mut text_metric);
        }
        GdiMetrics {
            font: Rc::clone(&self.inner),
            line_height: text_metric.tmHeight as f32,
            ascent: text_metric.tmAscent as f32,
            char_width: text_metric.tmAveCharWidth as f32,
        }
    }

    /// The regular font handle.
    pub fn handle(&self) -> HFONT {
        self.inner.regular
    }

    /// The font variant for a run style.
    fn handle_for(&self, style: Style) -> HFONT {
        match style {
            Style::Text {
                emphasis: true,
                strong: true,
                ..
            } => self.inner.bold,
            Style::Text { strong: true, .. } => self.inner.bold,
            Style::Text { emphasis: true, .. } => self.inner.italic,
            _ => self.inner.regular,
        }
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
}

impl TextMetrics for GdiMetrics {
    fn advance(&self, ch: char) -> f32 {
        if ch.is_control() {
            // Layout handles tabs and controls itself, exactly like the mock.
            return 0.0;
        }
        if ch.is_ascii() {
            // The font is monospace: the average width is the cell width, so
            // the hot path needs no GDI call.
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

/// [`Painter`] over a GDI device context.
pub struct GdiPainter<'a> {
    dc: HDC,
    font: &'a GdiFont,
    theme: &'a Theme,
}

impl<'a> GdiPainter<'a> {
    /// A painter drawing into `dc` with `font` and `theme`.
    pub fn new(dc: HDC, font: &'a GdiFont, theme: &'a Theme) -> Self {
        Self { dc, font, theme }
    }
}

impl Painter for GdiPainter<'_> {
    fn paint(&mut self, plan: &PaintPlan) {
        // SAFETY: `dc` is a live device context for the duration of the call
        // and every GDI object created here is deleted before returning.
        unsafe {
            let background = CreateSolidBrush(self.theme.background);
            let full = RECT {
                left: 0,
                top: 0,
                right: plan.width.ceil() as i32,
                bottom: plan.height.ceil() as i32,
            };
            FillRect(self.dc, &full, background);
            DeleteObject(background);

            let previous = SelectObject(self.dc, self.font.handle());
            let mut selected = self.font.handle();
            SetBkMode(self.dc, TRANSPARENT as i32);
            let hit_brush = CreateSolidBrush(self.theme.find_hit);
            let active_hit_brush = CreateSolidBrush(self.theme.find_active);
            let selection_brush = CreateSolidBrush(self.theme.selection);
            // The composition underline uses the text color.
            let composition_brush = CreateSolidBrush(self.theme.text);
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
                    FillRect(self.dc, &rect, hit_brush);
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
                    FillRect(self.dc, &rect, selection_brush);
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
                    FillRect(self.dc, &rect, active_hit_brush);
                }
                for run in line.runs.iter().chain(line.composition.iter()) {
                    let font = self.font.handle_for(run.style);
                    if font != selected {
                        SelectObject(self.dc, font);
                        selected = font;
                    }
                    SetTextColor(self.dc, self.theme.style_color(run.style));
                    let units: Vec<u16> = run.text.encode_utf16().collect();
                    TextOutW(
                        self.dc,
                        run.x.round() as i32,
                        y,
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
                        FillRect(self.dc, &rect, composition_brush);
                    }
                }
                if let Some(caret) = line.caret.filter(|_| line.caret_visible) {
                    let brush = CreateSolidBrush(self.theme.caret);
                    let rect = RECT {
                        left: caret.x.round() as i32,
                        top: caret.y.round() as i32,
                        right: (caret.x + caret.width.max(1.0)).round() as i32,
                        bottom: (caret.y + caret.height).round() as i32,
                    };
                    FillRect(self.dc, &rect, brush);
                    DeleteObject(brush);
                }
            }
            DeleteObject(hit_brush);
            DeleteObject(active_hit_brush);
            DeleteObject(selection_brush);
            DeleteObject(composition_brush);
            if let Some(strip) = &plan.find {
                let background = CreateSolidBrush(self.theme.find_bar);
                let rect = RECT {
                    left: 0,
                    top: strip.y.round() as i32,
                    right: plan.width.ceil() as i32,
                    bottom: (strip.y + strip.height).ceil() as i32,
                };
                FillRect(self.dc, &rect, background);
                DeleteObject(background);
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
