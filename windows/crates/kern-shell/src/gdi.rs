//! GDI text metrics and painting: the frame renderer, with a hook for a
//! shaping backend's text.
//!
//! The same DPI-scaled font family backs both
//! measurement ([`GdiMetrics`] implements [`TextMetrics`]) and drawing
//! ([`GdiPainter`] consumes a [`PaintPlan`]). The family owns one `HFONT` per
//! style variant (regular, bold, italic, bold-italic) and a private memory DC
//! with the regular one selected for measurement; painting selects the same
//! `HFONT`s into the paint DC the host provides, so a run is measured and
//! drawn with one font object per variant. Heading sizes each use a lazily
//! created family shared by measurement and paint. Ordinary text uses
//! Consolas. Formulas use a proportional face with subscript coverage and
//! are measured as a whole with their actual weight and slant.
//!
//! Everything here is Win32 glue: the layout, wrapping and paint plan it
//! draws are decided by the platform-neutral layers and tested there.

mod label;
use kern_layout::{Cluster, ShapeStyle, ShapedRun};
use label::Label;
use std::cell::{OnceCell, RefCell};
use std::rc::Rc;

use kern_core::{CalloutKind, WidgetKind};
use kern_view::{CachingMetrics, TextMetrics};

use windows_sys::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateFontW, CreatePen, CreateSolidBrush, DeleteDC, DeleteObject,
    ExcludeClipRect, ExtTextOutW, FillRect, GetDC, GetStockObject, GetTextExtentExPointW,
    GetTextExtentPoint32W, GetTextMetricsW, IntersectClipRect, LineTo, MoveToEx, PatBlt, Polygon,
    Polyline, Rectangle, ReleaseDC, RestoreDC, RoundRect, SaveDC, SelectObject, SetBkMode,
    SetBrushOrgEx, SetDCBrushColor, SetDCPenColor, SetStretchBltMode, SetTextColor, StretchDIBits,
    TextOutW, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CLEARTYPE_QUALITY, DC_BRUSH, DC_PEN,
    DEFAULT_CHARSET, DIB_RGB_COLORS, ETO_RTLREADING, FF_MODERN, FF_ROMAN, FF_SWISS, FW_BOLD,
    FW_NORMAL, HALFTONE, HBRUSH, HDC, HFONT, HGDIOBJ, HPEN, PATINVERT, PS_DOT, PS_SOLID, SRCCOPY,
    TEXTMETRICW, TMPF_FIXED_PITCH, TRANSPARENT,
};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;

use crate::app::FindField;
use crate::config::{Config, DEFAULT_FONT_SIZE};
use crate::metrics::ConfigMetrics;
use crate::paint::{
    baseline_top, guarded_height, scale_for_dpi, BlockPaint, Color, DiagramPaint, DiagramShape,
    ImagePaint, LinePaint, PaintPlan, Painter, Style,
};
use crate::theme::Palette;

const TEXT_FACE: &str = "Consolas";
const UI_FACE: &str = "Segoe UI";
const PREFERRED_FORMULA: &str = "STIX Two Math";
const FALLBACK_FORMULA: &str = "Times New Roman";

/// Use the same family for measurement and drawing in both backends. A
/// document without formulas need never load the system font collection.
pub(crate) fn formula_face() -> &'static str {
    use windows_sys::Win32::Graphics::Gdi::{EnumFontFamiliesExW, LOGFONTW};
    static FACE: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
    unsafe extern "system" fn found(
        _: *const LOGFONTW,
        _: *const TEXTMETRICW,
        _: u32,
        data: isize,
    ) -> i32 {
        // SAFETY: the enumeration is synchronous and data is the stack
        // flag passed by the call below. Stop after the first match.
        unsafe { *(data as *mut bool) = true };
        0
    }
    FACE.get_or_init(|| {
        let mut font = LOGFONTW {
            lfCharSet: DEFAULT_CHARSET,
            ..Default::default()
        };
        let name = wide(PREFERRED_FORMULA);
        font.lfFaceName[..name.len()].copy_from_slice(&name);
        let mut installed = false;
        // SAFETY: the private DC and the stack arguments outlive the
        // enumeration, and no handles are retained.
        unsafe {
            let dc = CreateCompatibleDC(std::ptr::null_mut());
            if !dc.is_null() {
                EnumFontFamiliesExW(dc, &font, Some(found), (&raw mut installed) as isize, 0);
                DeleteDC(dc);
            }
        }
        if installed {
            PREFERRED_FORMULA
        } else {
            FALLBACK_FORMULA
        }
    })
}

pub(crate) fn math_italic() -> bool {
    formula_face() == FALLBACK_FORMULA
}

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

    fn for_run(shape: ShapeStyle, style: Style) -> Self {
        if shape.math && !math_italic() {
            return if shape.bold {
                Self::Bold
            } else {
                Self::Regular
            };
        }
        match (shape.bold, shape.italic) {
            (true, true) => Self::BoldItalic,
            (true, false) => Self::Bold,
            (false, true) => Self::Italic,
            (false, false) => Self::from_style(style),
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
            // Math is drawn slanted like TeX math variables.
            Style::Math { .. } => Variant::Italic,
            Style::Widget | Style::Composition | Style::DiagramLabel { .. } | Style::Syntax(_) => {
                Variant::Regular
            }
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
    headings: [OnceCell<Option<Rc<FontInner>>>; 4],
    formula: OnceCell<Option<Rc<FontInner>>>,
    equation: OnceCell<Option<Rc<FontInner>>>,
    chrome: OnceCell<Option<Rc<FontInner>>>,
    labels: OnceCell<Box<RefCell<label::Labels>>>,
    /// `TEXTMETRICW` of each variant, measured once at creation (indexed by
    /// [`Variant::index`]).
    text_metrics: [TEXTMETRICW; 4],
    /// The DPI the font was created for: a font-size change keeps it.
    dpi: u32,
    /// The logical font size the family was created at.
    font_size: f32,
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

impl FontInner {
    fn ui(self: &Rc<Self>) -> &Rc<Self> {
        self.chrome
            .get_or_init(|| {
                // SAFETY: this cache owns the lazily created family and its DC.
                unsafe { Self::create(self.dpi, 14.0, UI_FACE) }.map(Rc::new)
            })
            .as_ref()
            .unwrap_or(self)
    }

    fn for_shape(self: &Rc<Self>, style: ShapeStyle) -> &Rc<Self> {
        if style.math_panel {
            return self
                .equation
                .get_or_init(|| {
                    // SAFETY: the cache holds the scaled family and its private DC.
                    unsafe {
                        Self::create(self.dpi, self.font_size * style.scale(), formula_face())
                    }
                    .map(Rc::new)
                })
                .as_ref()
                .unwrap_or(self);
        }
        let scaled = self.for_heading(style);
        if !style.math {
            return scaled;
        }
        scaled
            .formula
            .get_or_init(|| {
                // SAFETY: this family owns its own DC and all font handles.
                unsafe { Self::create(scaled.dpi, scaled.font_size, formula_face()) }.map(Rc::new)
            })
            .as_ref()
            .unwrap_or(scaled)
    }

    fn for_heading(self: &Rc<Self>, style: ShapeStyle) -> &Rc<Self> {
        let Some(level) = style.heading.checked_sub(1) else {
            return self;
        };
        let Some(family) = self.headings.get(level as usize) else {
            return self;
        };
        family
            .get_or_init(|| {
                // SAFETY: the new family owns its own DC and font handles.
                unsafe { Self::create(self.dpi, self.font_size * style.scale(), TEXT_FACE) }
                    .map(Rc::new)
            })
            .as_ref()
            .unwrap_or(self)
    }

    /// Create the family at `font_size` logical pixels for `dpi`.
    ///
    /// The screen DC only supplies a device for the memory DC: the fonts
    /// themselves are size- and DPI-explicit, so this works without a window
    /// (a font-size change rebuilds the family from the live metrics).
    ///
    /// # Safety
    ///
    /// Calls GDI. Every object created is owned by the result or deleted
    /// before returning `None`.
    unsafe fn create(dpi: u32, font_size: f32, face: &str) -> Option<Self> {
        // SAFETY: the caller accepts GDI calls; handles are checked and the
        // screen DC is released on every path.
        unsafe {
            let screen = GetDC(std::ptr::null_mut());
            if screen.is_null() {
                return None;
            }
            let dc = CreateCompatibleDC(screen);
            ReleaseDC(std::ptr::null_mut(), screen);
            if dc.is_null() {
                return None;
            }
            let extent = scale_for_dpi(font_size.round().max(1.0) as i32, dpi).max(1);
            let height = -extent;
            let mut variants: [HFONT; 4] = [std::ptr::null_mut(); 4];
            for variant in Variant::ALL {
                let (weight, italic) = match variant {
                    Variant::Regular => (FW_NORMAL as i32, 0),
                    Variant::Bold => (FW_BOLD as i32, 0),
                    Variant::Italic => (FW_NORMAL as i32, 1),
                    Variant::BoldItalic => (FW_BOLD as i32, 1),
                };
                let font = create_font(face, height, weight, italic);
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
                dc,
                previous,
                variants,
                headings: Default::default(),
                formula: OnceCell::new(),
                equation: OnceCell::new(),
                chrome: OnceCell::new(),
                labels: OnceCell::new(),
                text_metrics,
                dpi,
                font_size,
            })
        }
    }
}

/// The monospace font family and the memory DC it is measured on.
#[derive(Clone)]
pub struct GdiFont {
    inner: Rc<FontInner>,
}

impl GdiFont {
    /// Create the font family for `window` at the default size, scaled to its
    /// DPI.
    ///
    /// Returns `None` when GDI cannot create the DC or the fonts; the caller
    /// decides how to report it.
    ///
    /// # Safety
    ///
    /// `window` must be a live window handle.
    pub unsafe fn new(window: HWND) -> Option<Self> {
        // SAFETY: the caller guarantees a live window.
        unsafe { Self::new_at(window, DEFAULT_FONT_SIZE) }
    }

    /// Create the font family for `window` at `font_size` logical pixels,
    /// scaled to its DPI.
    ///
    /// # Safety
    ///
    /// `window` must be a live window handle.
    pub unsafe fn new_at(window: HWND, font_size: f32) -> Option<Self> {
        Self::new_for_dpi(unsafe { GetDpiForWindow(window) }, font_size)
    }

    /// The metrics measured with this font.
    pub fn metrics(&self) -> GdiMetrics {
        GdiMetrics::from_inner(Rc::clone(&self.inner))
    }

    pub(crate) fn ui_handle(&self) -> HFONT {
        self.inner.ui().variants[Variant::Regular.index()]
    }

    pub(crate) fn ui_width(&self, text: &str) -> f32 {
        text_width(self.inner.ui().dc, text) as f32
    }

    pub(crate) fn ui_height(&self) -> f32 {
        self.inner.ui().text_metrics[Variant::Regular.index()].tmHeight as f32
    }

    pub(crate) fn ui_bold_handle(&self) -> HFONT {
        self.inner.ui().variants[Variant::Bold.index()]
    }

    /// The regular font handle.
    pub fn handle(&self) -> HFONT {
        self.inner.variants[Variant::Regular.index()]
    }

    /// The DPI the family was created for.
    pub fn dpi(&self) -> u32 {
        self.inner.dpi
    }

    /// The logical font size the family was created at.
    pub fn font_size(&self) -> f32 {
        self.inner.font_size
    }

    /// Use the scale delivered by WM_DPICHANGED without re-querying the
    /// window while it is still moving between monitors.
    pub(crate) fn new_for_dpi(dpi: u32, font_size: f32) -> Option<Self> {
        // SAFETY: GDI object creation; the result owns every object.
        unsafe { FontInner::create(dpi.max(96), font_size, TEXT_FACE) }.map(|inner| Self {
            inner: Rc::new(inner),
        })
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
unsafe fn create_font(face: &str, height: i32, weight: i32, italic: u32) -> HFONT {
    let family = if matches!(face, PREFERRED_FORMULA | FALLBACK_FORMULA) {
        FF_ROMAN
    } else if face == UI_FACE {
        FF_SWISS
    } else {
        FF_MODERN
    };
    let face = wide(face);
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
            u32::from(family),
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

impl GdiMetrics {
    /// Wrap a font family as metrics, reading the regular variant's measurements.
    fn from_inner(inner: Rc<FontInner>) -> Self {
        let regular = &inner.text_metrics[Variant::Regular.index()];
        let line_height = guarded_height(regular.tmHeight);
        // Read every field before `inner` moves into the struct.
        let ascent = if regular.tmAscent > 0 {
            (regular.tmAscent as f32).min(line_height)
        } else {
            // Degenerate metrics (a failed GetTextMetricsW) must not give an
            // all-zero advance or a baseline above the line: keep both usable.
            line_height * 0.8
        };
        let char_width = regular.tmAveCharWidth.max(1) as f32;
        // The ASCII fast path (advance == average char width) is only sound
        // for a genuinely fixed-pitch face; a substituted proportional font
        // falls back to per-char measurement.
        let fixed_pitch = regular.tmPitchAndFamily & TMPF_FIXED_PITCH == 0;
        Self {
            font: inner,
            line_height,
            ascent,
            char_width,
            fixed_pitch,
        }
    }

    /// These metrics at `font_size` logical pixels, or `None` when GDI cannot
    /// create the font.
    ///
    /// The family is rebuilt at the same DPI: line height, baseline and
    /// advances all come from the new font, so a font-size setting is a real
    /// re-measure through the metrics seam.
    pub fn with_font_size(&self, font_size: f32) -> Option<Self> {
        // SAFETY: GDI object creation; FontInner owns or deletes everything.
        let inner = unsafe { FontInner::create(self.font.dpi, font_size, TEXT_FACE) }?;
        Some(Self::from_inner(Rc::new(inner)))
    }

    /// Measure all partial extents in a single GDI call. Layout keeps one
    /// source atom but needs the internal widths for wrapping, including
    /// at the scaled sizes used in headings.
    fn shape_formula(&self, text: &str, style: ShapeStyle) -> Option<ShapedRun> {
        let family = self.font.for_shape(style);
        let variant = Variant::for_run(style, Style::Math { display: false });
        let units: Vec<u16> = text.encode_utf16().collect();
        let mut edges = vec![0i32; units.len()];
        let count = i32::try_from(units.len()).ok()?;
        let mut fit = 0;
        let mut size = SIZE::default();
        // SAFETY: the DC is private to this thread. There is one output
        // per input UTF-16 unit. Restore the font even if the call fails.
        unsafe {
            let old = SelectObject(family.dc, family.variants[variant.index()]);
            if old.is_null() {
                return None;
            }
            let ok = GetTextExtentExPointW(
                family.dc,
                units.as_ptr(),
                count,
                i32::MAX,
                &mut fit,
                edges.as_mut_ptr(),
                &mut size,
            );
            SelectObject(family.dc, old);
            if ok == 0 || fit != count || size.cx < 0 {
                return None;
            }
        }
        let mut clusters = Vec::with_capacity(units.len());
        let mut end = 0;
        let mut left = 0;
        for (at, ch) in text.char_indices() {
            end += ch.len_utf16();
            let right = if end == units.len() {
                size.cx
            } else {
                edges[end - 1].clamp(left, size.cx)
            };
            clusters.push(Cluster {
                range: at..at + ch.len_utf8(),
                advance: (right - left) as f32,
            });
            left = right;
        }
        Some(ShapedRun {
            advance: size.cx as f32,
            clusters,
        })
    }

    /// The font family these metrics measure with.
    ///
    /// The painter draws with the same family (cloned `Rc`), so measurement
    /// and painting can never diverge after a font-size change.
    pub fn font(&self) -> GdiFont {
        GdiFont {
            inner: Rc::clone(&self.font),
        }
    }
}

impl TextMetrics for GdiMetrics {
    fn advance_styled(&self, ch: char, style: ShapeStyle) -> f32 {
        if style.math && !ch.is_control() {
            if let Some(run) = self.shape_formula(ch.encode_utf8(&mut [0; 4]), style) {
                return run.advance;
            }
        }
        if style.heading == 0 {
            return self.advance(ch);
        }
        Self::from_inner(Rc::clone(self.font.for_shape(style))).advance(ch)
    }

    fn shape_styled(&self, text: &str, style: ShapeStyle) -> ShapedRun {
        if style.math && !text.is_empty() && !text.contains('\t') {
            if let Some(run) = self.shape_formula(text, style) {
                return run;
            }
        }
        if style.heading == 0 {
            return self.shape(text);
        }
        Self::from_inner(Rc::clone(self.font.for_shape(style))).shape(text)
    }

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

impl ConfigMetrics for CachingMetrics<GdiMetrics> {
    /// A settings change rebuilds the GDI font at the configured size; the
    /// cache starts empty because every key belongs to the old font.
    fn with_config(&self, config: &Config) -> Option<Self> {
        self.inner()
            .with_font_size(config.font_size)
            .map(CachingMetrics::new)
    }
}

/// Convert an sRGB color to a Win32 `COLORREF` (`0x00BBGGRR`).
pub fn colorref(color: Color) -> COLORREF {
    u32::from(color.r) | (u32::from(color.g) << 8) | (u32::from(color.b) << 16)
}

/// Solid brushes and pens reused across frames.
///
/// The host recreates the set when the palette changes (a settings change),
/// so a frame allocates no GDI object: one `CreateSolidBrush` or `CreatePen`,
/// deleted with `DeleteObject`, per color per theme - not per paint (plus one
/// per caret).
pub struct GdiBrushes {
    background: HBRUSH,
    selection: HBRUSH,
    find_hit: HBRUSH,
    find_active: HBRUSH,
    find_bar: HBRUSH,
    composition: HBRUSH,
    caret: HBRUSH,
    insertion_mask: HBRUSH,
    marker: HBRUSH,
    diagram_node_fill: HBRUSH,
    surface: HBRUSH,
    quote: HBRUSH,
    border: HBRUSH,
    images: std::cell::RefCell<crate::image::raster::RasterCache>,
    diagram_node_border: HPEN,
    diagram_edge: HPEN,
    diagram_edge_dotted: HPEN,
    diagram_edge_thick: HPEN,
    spelling: COLORREF,
    /// The palette the objects were created from: the painter checks it
    /// against the plan's palette.
    palette: Palette,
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

    pub(crate) fn panel(&self) -> HBRUSH {
        self.find_bar
    }

    /// The palette these objects were created from.
    pub fn palette(&self) -> Palette {
        self.palette
    }

    /// Create every brush and pen of `palette`; `None` when GDI cannot create
    /// one (a partial set is deleted, never leaked).
    pub fn new(palette: &Palette) -> Option<Self> {
        let surfaces = palette.surfaces();
        let brush_colors = [
            colorref(palette.background),
            colorref(palette.selection),
            colorref(palette.find_hit),
            colorref(palette.find_active),
            colorref(palette.find_bar),
            colorref(palette.composition),
            colorref(palette.caret),
            colorref(palette.marker),
            colorref(palette.diagram_node_fill),
            colorref(surfaces.table),
            colorref(if *palette == Palette::HIGH_CONTRAST {
                palette.marker
            } else {
                palette.background.mix(palette.text, 56)
            }),
            colorref(palette.background.mix(surfaces.quote[0], 217)),
            // Same RGB XOR as the bitmap passed to CreateCaret. A zero
            // mask means the system uses an inverting solid caret.
            match colorref(palette.insertion_color()) ^ colorref(palette.background) {
                0 => 0x00ff_ffff,
                mask => mask,
            },
        ];
        // (width, style, color) of every pen.
        let pen_specs = [
            (1, PS_SOLID, colorref(palette.diagram_node_border)),
            (1, PS_SOLID, colorref(palette.diagram_edge)),
            (1, PS_DOT, colorref(palette.diagram_edge)),
            (2, PS_SOLID, colorref(palette.diagram_edge)),
        ];
        // SAFETY: plain GDI object creation/deletion on owned handles.
        unsafe {
            let mut brushes: [HBRUSH; 13] = [std::ptr::null_mut(); 13];
            for (brush, color) in brushes.iter_mut().zip(brush_colors) {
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
            let mut pens: [HPEN; 4] = [std::ptr::null_mut(); 4];
            for (pen, (width, style, color)) in pens.iter_mut().zip(pen_specs) {
                *pen = CreatePen(style, width, color);
                if pen.is_null() {
                    for brush in brushes {
                        if !brush.is_null() {
                            DeleteObject(brush);
                        }
                    }
                    for pen in pens {
                        if !pen.is_null() {
                            DeleteObject(pen);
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
                marker: brushes[7],
                diagram_node_fill: brushes[8],
                surface: brushes[9],
                border: brushes[10],
                quote: brushes[11],
                insertion_mask: brushes[12],
                images: Default::default(),
                diagram_node_border: pens[0],
                diagram_edge: pens[1],
                diagram_edge_dotted: pens[2],
                diagram_edge_thick: pens[3],
                spelling: colorref(palette.spelling_color()),
                palette: *palette,
            })
        }
    }
}

impl Drop for GdiBrushes {
    fn drop(&mut self) {
        // SAFETY: deletes the objects this value created; nothing uses them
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
                self.insertion_mask,
                self.marker,
                self.diagram_node_fill,
                self.surface,
                self.quote,
                self.border,
            ] {
                if !brush.is_null() {
                    DeleteObject(brush);
                }
            }
            for pen in [
                self.diagram_node_border,
                self.diagram_edge,
                self.diagram_edge_dotted,
                self.diagram_edge_thick,
            ] {
                if !pen.is_null() {
                    DeleteObject(pen);
                }
            }
        }
    }
}

/// A text-drawing strategy inside the GDI painter.
///
/// The GDI painter owns the frame's fills, highlights, caret and chrome; a
/// shaping backend takes over just the editor text of one line by implementing
/// this. Returning `false` means the sink could not draw (a failed COM object,
/// a bad layout) and the painter draws the line with GDI instead, so a shaping
/// failure degrades one line, never the frame.
pub trait LineTextSink {
    /// Draw the text runs (and the composition run) of `line` into `dc`.
    ///
    /// `dc` is the painter's live device context; the sink must not change
    /// its state beyond what it restores itself (the painter restores the DC
    /// before returning).
    fn draw_line(&mut self, dc: HDC, line: &LinePaint, palette: &Palette) -> bool;
}

/// [`Painter`] over a GDI device context.
pub struct GdiPainter<'a> {
    dc: HDC,
    font: &'a GdiFont,
    brushes: &'a GdiBrushes,
    /// An optional shaping backend for the editor text; chrome stays GDI.
    text_sink: Option<&'a mut dyn LineTextSink>,
    native_find: Option<(i32, i32)>,
    damage: Option<(i32, i32)>,
}

impl<'a> GdiPainter<'a> {
    /// A painter drawing into `dc` with `font` and the host's retained
    /// brushes. Colors come from the plan's palette, never from the painter.
    pub fn new(dc: HDC, font: &'a GdiFont, brushes: &'a GdiBrushes) -> Self {
        Self {
            dc,
            font,
            brushes,
            text_sink: None,
            native_find: None,
            damage: None,
        }
    }

    /// Leave field contents to the EDIT child windows if the host has them.
    pub(crate) fn with_native_find(mut self, native: Option<(i32, i32)>) -> Self {
        self.native_find = native;
        self
    }

    /// Keep the rest of a previously painted back buffer untouched.
    pub(crate) fn with_damage(mut self, damage: Option<(i32, i32)>) -> Self {
        self.damage = damage;
        self
    }

    /// This painter with `sink` drawing the editor text instead of GDI.
    pub fn with_text_sink(mut self, sink: &'a mut dyn LineTextSink) -> Self {
        self.text_sink = Some(sink);
        self
    }
}

impl Painter for GdiPainter<'_> {
    fn paint(&mut self, plan: &PaintPlan) {
        // The retained brushes must belong to this frame's palette: the host
        // rebuilds them on a palette change. If that failed (or a palette was
        // installed directly), paint the frame with its own brushes instead of
        // mixing old fills with new text colors. This is a fallback, not a
        // trap: a stale retained set must never take the editor down.
        let stale = self.brushes.palette() != plan.palette;
        let fallback;
        let brushes = if stale {
            fallback = GdiBrushes::new(&plan.palette);
            fallback.as_ref().unwrap_or(self.brushes)
        } else {
            self.brushes
        };
        // SAFETY: `dc` is a live device context for the duration of the call,
        // every GDI object used is owned by the painter's borrowed owners (or
        // by `fallback`, alive for the call), and the clip state is restored
        // before returning.
        unsafe {
            // Everything stays inside the plan's extent (the editor viewport
            // plus the find strip): during a coalesced resize the plan still
            // describes the old size and must not draw over the frame.
            let (width, height) = plan.pixel_size();
            let saved = SaveDC(self.dc);
            let mut damage = None;
            if saved != 0 {
                IntersectClipRect(self.dc, 0, 0, width, height);
                if let Some((top, bottom)) = self.damage {
                    // The retained band is in document coordinates. Keep
                    // both strips outside the excluded region so a count
                    // or focus change can repaint without shaping any text.
                    let chrome = plan
                        .find
                        .as_ref()
                        .map(|s| s.y)
                        .or_else(|| plan.status.as_ref().map(|s| s.rect.y))
                        .map_or(height, |y| y.round() as i32);
                    ExcludeClipRect(self.dc, 0, 0, width, top);
                    if bottom < chrome {
                        ExcludeClipRect(self.dc, 0, bottom, width, chrome);
                    }
                    damage = self.damage;
                }
            }
            let full = RECT {
                left: 0,
                top: 0,
                right: width,
                bottom: height,
            };
            FillRect(self.dc, &full, brushes.background);

            let previous = SelectObject(self.dc, self.font.handle());
            let mut selected = self.font.handle();
            let ui = self.font.inner.ui();
            let ui_font = ui.variants[Variant::Regular.index()];
            let ui_metrics = ui.text_metrics[Variant::Regular.index()];
            SetBkMode(self.dc, TRANSPARENT as i32);
            let surfaces = plan.palette.surfaces();
            for line in &plan.lines {
                if damage.is_some_and(|(top, bottom)| {
                    let (start, end) = line.pixel_band();
                    bottom <= top || start >= bottom || end <= top
                }) {
                    continue;
                }
                let saved_font = selected;
                let clip = if let Some((left, right)) = line.clip {
                    let level = SaveDC(self.dc);
                    if level != 0 {
                        IntersectClipRect(
                            self.dc,
                            left.round() as i32,
                            0,
                            right.round() as i32,
                            height,
                        );
                    }
                    level
                } else {
                    0
                };
                let y = line.y.round() as i32;
                for marker in &line.markers {
                    match marker {
                        BlockPaint::TableBar { track, thumb } => {
                            let band = pixel_rect(*track);
                            FillRect(self.dc, &band, brushes.surface);
                            let mut grip = pixel_rect(*thumb);
                            let pad = ((grip.bottom - grip.top) / 4).max(1);
                            grip.top += pad;
                            grip.bottom -= pad;
                            FillRect(self.dc, &grip, brushes.marker);
                        }
                        BlockPaint::TableRow {
                            rect,
                            dividers,
                            header,
                            divider,
                        } => {
                            let bounds = pixel_rect(*rect);
                            if *header || *divider {
                                FillRect(self.dc, &bounds, brushes.surface);
                            }
                            let mut rule = bounds;
                            if *header {
                                rule.bottom = rule.top + 1;
                                FillRect(self.dc, &rule, brushes.border);
                            } else {
                                rule.top = rule.bottom - 1;
                                FillRect(self.dc, &rule, brushes.border);
                            }
                            for x in [bounds.left, bounds.right - 1]
                                .into_iter()
                                .chain(dividers.iter().map(|x| (line.x + x).round() as i32))
                            {
                                rule = RECT {
                                    left: x,
                                    right: x + 1,
                                    ..bounds
                                };
                                FillRect(self.dc, &rule, brushes.border);
                            }
                        }
                        BlockPaint::Card {
                            rect,
                            callout,
                            first,
                            last,
                        } => {
                            let bounds = pixel_rect(*rect);
                            let high_contrast = plan.palette == Palette::HIGH_CONTRAST;
                            let accents = surfaces.callout;
                            let (tint, icon, title) = match callout {
                                Some(CalloutKind::Note) => (accents[0], "i", "Note"),
                                Some(CalloutKind::Tip) => (accents[1], "✦", "Tip"),
                                Some(CalloutKind::Success) => (accents[2], "✓", "Success"),
                                Some(CalloutKind::Warning) => (accents[3], "!", "Warning"),
                                Some(CalloutKind::Caution) => (accents[4], "!", "Caution"),
                                Some(CalloutKind::Important) => (accents[5], "◆", "Important"),
                                None => (plan.palette.text, "", ""),
                            };
                            let fill = if callout.is_some() {
                                plan.palette.background.mix(tint, 17)
                            } else {
                                surfaces.code_fill
                            };
                            let border = if high_contrast {
                                plan.palette.marker
                            } else if callout.is_some() {
                                plan.palette.background.mix(tint, 48)
                            } else {
                                surfaces.code_border
                            };
                            let em = ui_metrics.tmHeight.max(8);
                            let saved = SaveDC(self.dc);
                            if saved != 0 {
                                IntersectClipRect(
                                    self.dc,
                                    bounds.left,
                                    bounds.top,
                                    bounds.right,
                                    bounds.bottom,
                                );
                                let mut panel = bounds;
                                if !first {
                                    panel.top -= em;
                                }
                                if !last {
                                    panel.bottom += em;
                                }
                                rounded(self.dc, panel, em, fill, border);
                                if callout.is_some() {
                                    rounded(
                                        self.dc,
                                        RECT {
                                            right: panel.left + (em / 5).max(3),
                                            ..panel
                                        },
                                        4,
                                        tint,
                                        tint,
                                    );
                                }
                                RestoreDC(self.dc, saved);
                            } else {
                                FillRect(self.dc, &bounds, brushes.surface);
                            }
                            if *first
                                && callout.is_some()
                                && line.x.round() as i32 - bounds.left > em
                            {
                                let font = ui.variants[Variant::Bold.index()];
                                if selected != font {
                                    SelectObject(self.dc, font);
                                    selected = font;
                                }
                                let cy = (line.y + line.baseline).round() as i32
                                    - ui_metrics.tmAscent
                                    + em / 2
                                    - 1;
                                let cx = (line.x.round() as i32 + bounds.left + em / 5) / 2;
                                let r = (em / 2).min((line.x as i32 - bounds.left) / 3);
                                rounded(
                                    self.dc,
                                    RECT {
                                        left: cx - r,
                                        top: cy - r,
                                        right: cx + r,
                                        bottom: cy + r,
                                    },
                                    2 * r,
                                    tint,
                                    tint,
                                );
                                SetTextColor(self.dc, colorref(plan.palette.background));
                                draw_text(
                                    self.dc,
                                    cx - text_width(self.dc, icon) / 2,
                                    cy - em / 2 - 1,
                                    icon,
                                );
                                if line.runs.is_empty()
                                    && line.images.is_empty()
                                    && line.composition.is_none()
                                {
                                    SetTextColor(self.dc, colorref(tint));
                                    draw_text(
                                        self.dc,
                                        line.x.round() as i32 + 2,
                                        cy - em / 2,
                                        title,
                                    );
                                }
                            }
                        }
                        BlockPaint::Equation(rect) => {
                            let bounds = pixel_rect(*rect);
                            let em = ui_metrics.tmHeight.max(8);
                            let fill = plan.palette.background;
                            let tint = plan.palette.link;
                            let edge = if plan.palette == Palette::HIGH_CONTRAST {
                                plan.palette.text
                            } else {
                                fill.mix(plan.palette.text, 56)
                            };
                            rounded(self.dc, bounds, em, fill, edge);
                            let accent = RECT {
                                left: bounds.left + 1,
                                right: bounds.left + 1 + (em / 5).max(2),
                                top: bounds.top + em / 2,
                                bottom: bounds.bottom - em / 2,
                            };
                            if accent.right < bounds.right {
                                rounded(self.dc, accent, 4, tint, tint);
                            }
                            if selected != ui_font {
                                SelectObject(self.dc, ui_font);
                                selected = ui_font;
                            }
                            let w = text_width(self.dc, "MATH");
                            let x = bounds.right - w - em;
                            let y = bounds.top + (em / 5).max(1);
                            // Skip the badge if the content could overlap it.
                            if x > bounds.left + em
                                && rect.height >= em as f32 * 3.0
                                && line.baseline > em as f32 * 0.7
                            {
                                SetTextColor(self.dc, colorref(plan.palette.marker));
                                draw_text(self.dc, x, y, "MATH");
                            }
                        }
                        BlockPaint::Panel(rect) => {
                            FillRect(self.dc, &pixel_rect(*rect), brushes.surface);
                        }
                        BlockPaint::CodeHeader {
                            language,
                            copy,
                            copied,
                        } => {
                            let font = if ui_metrics.tmHeight as f32 <= copy.height.round() {
                                ui_font
                            } else {
                                self.font.handle()
                            };
                            if selected != font {
                                SelectObject(self.dc, font);
                                selected = font;
                            }
                            paint_code_header(
                                self.dc,
                                line.x.round() as i32,
                                pixel_rect(*copy),
                                language,
                                *copied,
                                plan.palette,
                            );
                        }
                        BlockPaint::List { label, right } => {
                            let font = self.font.handle();
                            if selected != font {
                                SelectObject(self.dc, font);
                                selected = font;
                            }
                            SetTextColor(self.dc, colorref(plan.palette.marker));
                            draw_right(
                                self.dc,
                                right.round() as i32,
                                (line.y + line.baseline - self.font.ascent_for(Style::PLAIN))
                                    .round() as i32,
                                label,
                            );
                        }
                        BlockPaint::Task { rect, checked, .. } => {
                            let bounds = pixel_rect(*rect);
                            let diameter = ((bounds.right - bounds.left) / 2).max(3);
                            let (fill, stroke) = if *checked {
                                (plan.palette.link, plan.palette.link)
                            } else {
                                (plan.palette.background, plan.palette.marker)
                            };
                            rounded(self.dc, bounds, diameter, fill, stroke);
                            if *checked {
                                // A two-segment tick, scaled with the box.
                                let mut dot = RECT::default();
                                let size = (bounds.right - bounds.left).max(1);
                                for dx in size / 5..size * 4 / 5 {
                                    dot.left = bounds.left + dx;
                                    dot.top = bounds.top + size * 2 / 3 - (dx - size * 2 / 5).abs();
                                    dot.right = dot.left + 1;
                                    dot.bottom = dot.top + (size / 7).max(2);
                                    FillRect(self.dc, &dot, brushes.background);
                                }
                            }
                        }
                        BlockPaint::Quote { bar, fill } => {
                            if let Some(fill) = fill {
                                let tint = surfaces.quote[1];
                                rounded(self.dc, pixel_rect(*fill), 4, tint, tint);
                            }
                            FillRect(self.dc, &pixel_rect(*bar), brushes.quote);
                        }
                        BlockPaint::Rule(rect) => {
                            FillRect(self.dc, &pixel_rect(*rect), brushes.marker);
                        }
                    }
                }
                // Inline code backgrounds sit below selection and search.
                if !line
                    .markers
                    .iter()
                    .any(|m| matches!(m, BlockPaint::Card { callout: None, .. }))
                {
                    for run in &line.runs {
                        if matches!(
                            run.style,
                            Style::Text {
                                code: true,
                                marker: false,
                                ..
                            }
                        ) {
                            let em = self.font.inner.font_size * self.font.inner.dpi as f32 / 96.0
                                * run.shape.scale();
                            let bounds = RECT {
                                left: run.x.round() as i32 - 1,
                                right: (run.x + run.width).round() as i32 + 1,
                                top: (line.y + line.baseline - em).max(line.y).round() as i32,
                                bottom: (line.y + line.baseline + em * 0.28)
                                    .min(line.y + line.height)
                                    .round() as i32,
                            };
                            let tint = surfaces.inline_fill;
                            rounded(self.dc, bounds, (em * 0.38) as i32, tint, tint);
                        }
                    }
                }
                // Diagram geometry sits under its highlights and labels:
                // boxes and edges first, then the fills, then the text pass.
                for diagram in &line.diagrams {
                    draw_diagram(self.dc, diagram, brushes);
                }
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
                    FillRect(self.dc, &rect, brushes.find_hit);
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
                    FillRect(self.dc, &rect, brushes.selection);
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
                    FillRect(self.dc, &rect, brushes.find_active);
                }
                // A shaping backend draws this line's text; when it cannot,
                // the GDI loop below does, so a line is never left blank.
                let drawn_by_sink = match self.text_sink.as_mut() {
                    Some(sink) => sink.draw_line(self.dc, line, &plan.palette),
                    None => false,
                };
                if !drawn_by_sink {
                    for run in line.runs.iter().chain(line.composition.iter()) {
                        // One variant per run: the same HFONT measures (its
                        // ascent places the baseline) and draws the run.
                        let family = self.font.inner.for_shape(run.shape);
                        let variant = Variant::for_run(run.shape, run.style).index();
                        let font = family.variants[variant];
                        if font != selected {
                            SelectObject(self.dc, font);
                            selected = font;
                        }
                        SetTextColor(
                            self.dc,
                            colorref(plan.palette.run_color(run.style, run.shape)),
                        );
                        let draw_y = baseline_top(
                            line.y,
                            line.baseline,
                            family.text_metrics[variant].tmAscent as f32,
                        )
                        .round() as i32;
                        let units: Vec<u16> = run.text.encode_utf16().collect();
                        if run.shape.rtl {
                            ExtTextOutW(
                                self.dc,
                                run.x.round() as i32,
                                draw_y,
                                ETO_RTLREADING,
                                std::ptr::null(),
                                units.as_ptr(),
                                units.len() as u32,
                                std::ptr::null(),
                            );
                        } else {
                            TextOutW(
                                self.dc,
                                run.x.round() as i32,
                                draw_y,
                                units.as_ptr(),
                                units.len() as i32,
                            );
                        }
                    }
                    // Diagram labels carry their own top edge (a diagram has
                    // many text lines inside one tall widget line).
                    for label in line.diagrams.iter().flat_map(|diagram| &diagram.labels) {
                        let style = Style::DiagramLabel { edge: label.edge };
                        let font = self.font.handle_for(style);
                        if font != selected {
                            SelectObject(self.dc, font);
                            selected = font;
                        }
                        SetTextColor(self.dc, colorref(plan.palette.style_color(style)));
                        let draw_y =
                            baseline_top(label.y, line.baseline, self.font.ascent_for(style))
                                .round() as i32;
                        let units: Vec<u16> = label.text.encode_utf16().collect();
                        TextOutW(
                            self.dc,
                            label.x.round() as i32,
                            draw_y,
                            units.as_ptr(),
                            units.len() as i32,
                        );
                    }
                }
                // Share strike geometry between the DirectWrite and GDI paths.
                for run in &line.runs {
                    if matches!(
                        run.style,
                        Style::Text {
                            strikethrough: true,
                            marker: false,
                            ..
                        }
                    ) {
                        let em = self.font.inner.font_size * self.font.inner.dpi as f32 / 96.0
                            * run.shape.scale();
                        let top = (line.y + line.baseline - em * 0.32).round() as i32;
                        let rect = RECT {
                            left: run.x.round() as i32,
                            right: (run.x + run.width).round() as i32,
                            top,
                            bottom: top + (em / 16.0).round().max(1.0) as i32,
                        };
                        FillRect(self.dc, &rect, brushes.caret);
                    }
                }
                // Image widgets paint over their cell: the decoded pixels
                // into the rectangle the layout reserved, clipped to it.
                for image in &line.images {
                    draw_image(self.dc, image, brushes);
                }
                if !line.spelling.is_empty() {
                    spelling_waves(self.dc, line, width, self.font.dpi(), brushes.spelling);
                }
                if let Some(run) = &line.composition {
                    // Underline just below the baseline: the composition is
                    // an overlay, so it is drawn, not inserted. Both text
                    // backends leave it to this pass.
                    let underline_y = y + line.baseline.round() as i32 + 1;

                    let rect = RECT {
                        left: run.x.round() as i32,
                        top: underline_y,
                        right: (run.x + run.width).round() as i32,
                        bottom: underline_y + 1,
                    };
                    FillRect(self.dc, &rect, brushes.composition);
                }
                if let Some(caret) = line.caret.filter(|_| line.caret_visible) {
                    let rect = RECT {
                        left: caret.x.round() as i32,
                        top: caret.y.round() as i32,
                        right: (caret.x + caret.width.max(1.0)).round() as i32,
                        bottom: (caret.y + caret.height).round() as i32,
                    };
                    let previous = SelectObject(self.dc, brushes.insertion_mask);
                    let ok = !previous.is_null()
                        && PatBlt(
                            self.dc,
                            rect.left,
                            rect.top,
                            rect.right - rect.left,
                            rect.bottom - rect.top,
                            PATINVERT,
                        ) != 0;
                    if !previous.is_null() {
                        SelectObject(self.dc, previous);
                    }
                    if !ok {
                        FillRect(self.dc, &rect, brushes.caret);
                    }
                }
                if clip != 0 {
                    RestoreDC(self.dc, clip);
                    selected = saved_font;
                }
            }
            if let Some(strip) = &plan.find {
                let rect = RECT {
                    left: 0,
                    top: strip.y.round() as i32,
                    right: width,
                    bottom: (strip.y + strip.height).ceil() as i32,
                };
                FillRect(self.dc, &rect, brushes.find_bar);
                SelectObject(self.dc, ui_font);
                SetTextColor(self.dc, colorref(plan.palette.text));
                let rows = if strip.replace_visible { 2.0 } else { 1.0 };
                let row_height = ((strip.height - 8.0) / rows).max(1.0);
                let top = strip.y.round() as i32
                    + if self.native_find.is_some() {
                        4 + (row_height * 0.1).round() as i32
                    } else {
                        4
                    };
                let (count_left, right) = self
                    .native_find
                    .unwrap_or((0, plan.width.ceil() as i32 - 8));
                let marker = |field: FindField| {
                    if strip.field == Some(field) {
                        "> "
                    } else {
                        "  "
                    }
                };
                if self.native_find.is_none() {
                    let query: String = strip.query.chars().take(80).collect();
                    draw_text(
                        self.dc,
                        8,
                        top,
                        &format!("{}Find: {query}", marker(FindField::Query)),
                    );
                }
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
                            None if count == "1" => "1 match".to_string(),
                            None => format!("{count} matches"),
                        }
                    }
                });
                if !status.is_empty() && (right > count_left) {
                    let mut labels = ui.labels.get_or_init(Default::default).borrow_mut();
                    let label = labels.matches.get(self.dc, &status, right - count_left);
                    label.draw(self.dc, right - label.width, top);
                }
                if strip.replace_visible {
                    let row = top + row_height.round() as i32;
                    if self.native_find.is_none() {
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
            }
            if let Some(status) = &plan.status {
                // The status row is bottom chrome like the find strip: the
                // same surface color, a marker-colored top edge and the
                // normal text color. The first item is left-aligned, the rest
                // right-aligned as one group; the clip keeps text in the row.
                let rect = RECT {
                    left: status.rect.x.round() as i32,
                    top: status.rect.y.round() as i32,
                    right: (status.rect.x + status.rect.width).round() as i32,
                    bottom: (status.rect.y + status.rect.height).round() as i32,
                };
                FillRect(self.dc, &rect, brushes.find_bar);
                let edge = RECT {
                    left: rect.left,
                    top: rect.top,
                    right: rect.right,
                    bottom: rect.top + 1,
                };
                FillRect(self.dc, &edge, brushes.border);
                let clipped = SaveDC(self.dc);
                if clipped != 0 {
                    IntersectClipRect(self.dc, rect.left, rect.top, rect.right, rect.bottom);
                }
                SelectObject(self.dc, ui_font);
                SetTextColor(self.dc, colorref(plan.palette.text));
                let y = rect.top + ((rect.bottom - rect.top - ui_metrics.tmHeight) / 2).max(0);
                let left = rect.left + 8;
                let right = rect.right - 8;
                let row = (right - left).max(0);
                let left_value = status.items.first().map_or("", |(_, value)| value.as_str());
                let mut labels = ui.labels.get_or_init(Default::default).borrow_mut();
                let label::Labels {
                    file,
                    metadata,
                    summary,
                    ..
                } = &mut *labels;
                summary.clear();
                for (_, value) in status
                    .items
                    .iter()
                    .skip(1)
                    .filter(|(_, value)| !value.is_empty())
                {
                    if !summary.is_empty() {
                        summary.push_str("  ");
                    }
                    summary.push_str(value);
                }
                // Budget the right group first (it carries the position and
                // the message), then give the file item what is left: the
                // two groups can never overpaint each other, and each
                // degrades by eliding.
                let gap = 8;
                let tail = metadata.get(self.dc, summary, row * 3 / 5);
                let file = file.get(self.dc, left_value, row - tail.width - gap);
                file.draw(self.dc, left, y);
                tail.draw(self.dc, right - tail.width, y);
                if clipped != 0 {
                    RestoreDC(self.dc, clipped);
                }
            }
            if let Some(overlay) = &plan.overlay {
                // The list overlay (quick open, the outline or the command
                // palette): a secondary surface with the same fill/frame as
                // the sheet, one layer under it. The query row is the header,
                // the selected row the selection fill, the detail
                // right-aligned. Panel and row bands come from the plan's
                // whole-pixel geometry - the same numbers the mouse hit test
                // compares.
                let panel_rect = overlay.panel_rect();
                let panel = RECT {
                    left: panel_rect.x as i32,
                    top: panel_rect.y as i32,
                    right: panel_rect.right() as i32,
                    bottom: panel_rect.bottom() as i32,
                };
                rounded(
                    self.dc,
                    panel,
                    14,
                    plan.palette.find_bar,
                    plan.palette.background.mix(plan.palette.text, 80),
                );
                // The plan elides with its metrics; this clip is the
                // pixel-exact guarantee that nothing leaves the panel.
                let clipped = SaveDC(self.dc);
                if clipped != 0 {
                    IntersectClipRect(self.dc, panel.left, panel.top, panel.right, panel.bottom);
                }
                SelectObject(self.dc, ui_font);
                SetTextColor(self.dc, colorref(plan.palette.text));
                let left = panel.left + overlay.text_margin as i32;
                let label_left = left + overlay.marker_width.round() as i32;
                let right = panel.right - overlay.text_margin as i32;
                let query_y = overlay.query_y.round() as i32;
                draw_text(self.dc, left, query_y, ">");
                draw_text(self.dc, label_left, query_y, &overlay.query);
                if let Some(cell) = overlay.preedit {
                    let y = query_y + ui_metrics.tmAscent + 1;
                    let underline = RECT {
                        left: cell.x.round() as i32,
                        top: y,
                        right: cell.right().round() as i32,
                        bottom: y + 1,
                    };
                    FillRect(self.dc, &underline, brushes.composition);
                }
                draw_right(self.dc, right, query_y, &overlay.count);
                for (offset, row) in overlay.rows.iter().enumerate() {
                    if row.selected {
                        let band = overlay.row_rect(offset).expect("the row exists");
                        let selected = RECT {
                            left: band.x as i32,
                            top: band.y as i32,
                            right: band.right() as i32,
                            bottom: band.bottom() as i32,
                        };
                        FillRect(self.dc, &selected, brushes.selection);
                    }
                    let y = row.y.round() as i32;
                    // A reserved marker column keeps labels from jumping when
                    // the selection moves (the sheet does the same).
                    if row.selected {
                        draw_text(self.dc, left, y, ">");
                    }
                    draw_text(self.dc, label_left, y, &row.label);
                    if let Some(detail) = &row.detail {
                        draw_right(self.dc, right, y, detail);
                    }
                }
                if let Some(message) = &overlay.empty_message {
                    // The first row slot: one header height under the query.
                    let y = (overlay.query_y + overlay.header_height).round() as i32;
                    draw_text(self.dc, left, y, message);
                }
                draw_text(
                    self.dc,
                    left,
                    overlay.footer_y.round() as i32,
                    &overlay.footer,
                );
                if clipped != 0 {
                    RestoreDC(self.dc, clipped);
                }
            }
            if let Some(sheet) = &plan.sheet {
                // The sheet is the top overlay: drawn after the editor and
                // the find strip. The panel is a secondary surface (the find
                // bar color) with a marker-colored frame - in high contrast
                // the panel fill equals the editor background, so the frame is
                // what makes it read as a surface. The selected row is the
                // selection fill, with the normal text color over both (both
                // pairs are contrast-tested).
                let panel = RECT {
                    left: sheet.rect.x.round() as i32,
                    top: sheet.rect.y.round() as i32,
                    right: (sheet.rect.x + sheet.rect.width).round() as i32,
                    bottom: (sheet.rect.y + sheet.rect.height).round() as i32,
                };
                rounded(
                    self.dc,
                    panel,
                    14,
                    plan.palette.find_bar,
                    plan.palette.background.mix(plan.palette.text, 80),
                );
                // Whatever the font actually measures, sheet text never
                // leaves the panel: the plan elides with its metrics, this
                // clip is the pixel-exact guarantee behind it.
                let clipped = SaveDC(self.dc);
                if clipped != 0 {
                    IntersectClipRect(self.dc, panel.left, panel.top, panel.right, panel.bottom);
                }
                let palette = &plan.palette;
                let height = ui_metrics.tmHeight;
                let center = |rect: RECT, content: &str| {
                    let label = Label::fit(self.dc, content, rect.right - rect.left - 2);
                    label.draw(
                        self.dc,
                        (rect.left + rect.right - label.width) / 2,
                        (rect.top + rect.bottom - height) / 2,
                    );
                };
                let done = pixel_rect(sheet.done);
                let left = panel.left + (panel.right - done.right).max(0);
                let edge = palette.find_bar.mix(palette.text, 56);
                SelectObject(self.dc, ui.variants[Variant::Bold.index()]);
                SetTextColor(self.dc, colorref(palette.text));
                Label::fit(self.dc, "Settings", done.left - left - 8).draw(
                    self.dc,
                    left + 4,
                    (done.top + done.bottom - height) / 2,
                );
                rounded(self.dc, done, 10, palette.link, palette.link);
                SetTextColor(self.dc, colorref(palette.background));
                center(done, "Done");
                SelectObject(self.dc, ui_font);
                for row in &sheet.rows {
                    let top = row.y.round() as i32;
                    let bottom = (row.y + row.height).round() as i32;
                    if row.selected {
                        let selected = RECT {
                            left: left - 4,
                            top,
                            right: done.right + 4,
                            bottom,
                        };
                        rounded(self.dc, selected, 10, palette.selection, palette.selection);
                    }
                    let prev = pixel_rect(row.previous);
                    let next = pixel_rect(row.next);
                    SetTextColor(self.dc, colorref(palette.text));
                    Label::fit(self.dc, &row.label, prev.left - left - 12).draw(
                        self.dc,
                        left + 4,
                        (top + bottom - height) / 2,
                    );
                    let value = RECT {
                        left: prev.right + 2,
                        right: next.left - 2,
                        top,
                        bottom,
                    };
                    if row.row == crate::settings_sheet::SettingsRow::FontFamily {
                        SetTextColor(self.dc, colorref(palette.link));
                    }
                    center(value, &row.value);
                    let number = matches!(
                        row.row,
                        crate::settings_sheet::SettingsRow::FontSize
                            | crate::settings_sheet::SettingsRow::TabWidth
                    );
                    for (control, text) in [
                        (prev, if number { "−" } else { "‹" }),
                        (next, if number { "+" } else { "›" }),
                    ] {
                        if control.right <= control.left {
                            continue;
                        }
                        rounded(self.dc, control, 8, palette.background, edge);
                        SetTextColor(self.dc, colorref(palette.link));
                        center(control, text);
                    }
                }
                let bottom = sheet
                    .rows
                    .last()
                    .map_or(done.bottom, |row| (row.y + row.height).round() as i32);
                SetTextColor(self.dc, colorref(palette.marker));
                center(
                    RECT {
                        left,
                        top: bottom,
                        right: done.right,
                        bottom: panel.bottom,
                    },
                    &sheet.footer,
                );
                if clipped != 0 {
                    RestoreDC(self.dc, clipped);
                }
            }
            SelectObject(self.dc, previous);
            if saved != 0 {
                RestoreDC(self.dc, saved);
            }
        }
    }
}

/// Blit a display-sized, top-down BGRX DIB. A scroll normally needs
/// only a copy. A changed image, size or background rebuilds the pixels.
fn draw_image(dc: HDC, paint: &ImagePaint, brushes: &GdiBrushes) {
    let image = &paint.image;
    let rect = paint.rect;
    let left = rect.x.round() as i32;
    let top = rect.y.round() as i32;
    let right = (rect.x + rect.width).round() as i32;
    let bottom = (rect.y + rect.height).round() as i32;
    let dest_width = (right - left).max(0);
    let dest_height = (bottom - top).max(0);
    if dest_width == 0 || dest_height == 0 {
        return;
    }
    let width = image.width.min(dest_width as u32);
    let height = image.height.min(dest_height as u32);
    let Some(bits) =
        brushes
            .images
            .borrow_mut()
            .pixels(image, (width, height), brushes.palette.background)
    else {
        return;
    };
    let (width, height) = (width as i32, height as i32);
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            // Negative: a top-down DIB, the same row order as the decoded
            // pixels.
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            biSizeImage: (width as u32) * (height as u32) * 4,
            ..BITMAPINFOHEADER::default()
        },
        ..BITMAPINFO::default()
    };
    // SAFETY: `dc` is the painter's live device context, `bits` is a valid
    // buffer of `width * height` BGRX pixels and `info` describes it exactly;
    // the clip and stretch mode are restored before returning.
    unsafe {
        let saved = SaveDC(dc);
        if saved != 0 {
            IntersectClipRect(dc, left, top, right, bottom);
            if (width, height) != (dest_width, dest_height) {
                SetStretchBltMode(dc, HALFTONE);
                SetBrushOrgEx(dc, 0, 0, std::ptr::null_mut());
            }
        }
        StretchDIBits(
            dc,
            left,
            top,
            dest_width,
            dest_height,
            0,
            0,
            width,
            height,
            bits.as_ptr().cast(),
            &info,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
        if saved != 0 {
            RestoreDC(dc, saved);
        }
    }
}

/// Draw one Mermaid diagram's geometry: edges and arrowheads under the node
/// boxes, in window pixels.
///
/// Labels are not drawn here: they are text lines of the paint plan's text
/// pass, so the shaping backend draws them when it is active and GDI does
/// otherwise. Everything is clipped by the painter's frame clip.
fn draw_diagram(dc: HDC, diagram: &DiagramPaint, brushes: &GdiBrushes) {
    // SAFETY: `dc` is the painter's live device context; every GDI object
    // selected is owned by `brushes` and restored before returning.
    unsafe {
        for edge in &diagram.edges {
            let pen = if edge.dotted {
                brushes.diagram_edge_dotted
            } else if edge.thick {
                brushes.diagram_edge_thick
            } else {
                brushes.diagram_edge
            };
            let previous = SelectObject(dc, pen);
            if let Some((first, rest)) = edge.points.split_first() {
                MoveToEx(
                    dc,
                    first.x.round() as i32,
                    first.y.round() as i32,
                    std::ptr::null_mut(),
                );
                for point in rest {
                    LineTo(dc, point.x.round() as i32, point.y.round() as i32);
                }
                if edge.arrow {
                    // A straight connector has just two points. Its first
                    // point is also the start of its final segment.
                    if let Some([from, tip]) = edge.points.windows(2).next_back() {
                        draw_arrowhead(dc, *tip, *from);
                    }
                }
            }
            SelectObject(dc, previous);
        }
        for node in &diagram.nodes {
            let previous_brush = SelectObject(dc, brushes.diagram_node_fill);
            let previous_pen = SelectObject(dc, brushes.diagram_node_border);
            let left = node.rect.x.round() as i32;
            let top = node.rect.y.round() as i32;
            let right = (node.rect.x + node.rect.width).round() as i32;
            let bottom = (node.rect.y + node.rect.height).round() as i32;
            if right > left && bottom > top {
                match node.shape {
                    DiagramShape::Rectangle => {
                        Rectangle(dc, left, top, right, bottom);
                    }
                    DiagramShape::Rounded => {
                        RoundRect(dc, left, top, right, bottom, 10, 10);
                    }
                    DiagramShape::Diamond => {
                        let points = [
                            POINT {
                                x: (left + right) / 2,
                                y: top,
                            },
                            POINT {
                                x: right,
                                y: (top + bottom) / 2,
                            },
                            POINT {
                                x: (left + right) / 2,
                                y: bottom,
                            },
                            POINT {
                                x: left,
                                y: (top + bottom) / 2,
                            },
                        ];
                        Polygon(dc, points.as_ptr(), points.len() as i32);
                    }
                }
            }
            SelectObject(dc, previous_pen);
            SelectObject(dc, previous_brush);
        }
    }
}

/// Two short wings from `tip` back towards `from`: the arrowhead of a directed
/// edge. The stroke is the pen already selected into `dc`.
fn draw_arrowhead(dc: HDC, tip: kern_layout::Point, from: kern_layout::Point) {
    let dx = tip.x - from.x;
    let dy = tip.y - from.y;
    let length = (dx * dx + dy * dy).sqrt();
    if !length.is_finite() || length <= 0.01 {
        return;
    }
    let ux = dx / length;
    let uy = dy / length;
    // Wing length and half-angle: a readable head on a 1-2 px stroke.
    const SIZE: f32 = 7.0;
    const HALF_ANGLE: f32 = 0.5;
    // SAFETY: `dc` is live; the pen was selected by the caller.
    unsafe {
        for sign in [-1.0f32, 1.0] {
            let (sin, cos) = (HALF_ANGLE * sign).sin_cos();
            let wing_x = tip.x - SIZE * (ux * cos - uy * sin);
            let wing_y = tip.y - SIZE * (ux * sin + uy * cos);
            MoveToEx(
                dc,
                tip.x.round() as i32,
                tip.y.round() as i32,
                std::ptr::null_mut(),
            );
            LineTo(dc, wing_x.round() as i32, wing_y.round() as i32);
        }
    }
}

fn pixel_rect(rect: kern_view::Rect) -> RECT {
    RECT {
        left: rect.x.round() as i32,
        top: rect.y.round() as i32,
        right: rect.right().round() as i32,
        bottom: rect.bottom().round() as i32,
    }
}

/// The table viewport is already clipped and the glyphs from either text
/// backend are in the same DC. Batch the wave into short connected paths.
fn spelling_waves(dc: HDC, line: &LinePaint, width: i32, dpi: u32, color: COLORREF) {
    let px = scale_for_dpi(1, dpi).clamp(1, 4);
    let amplitude = 2 * px;
    let y = ((line.y + line.baseline).round() as i32 + px)
        .min((line.y + line.height).round() as i32 - amplitude - px);
    let mut points = [POINT { x: 0, y: 0 }; 65];
    // SAFETY: select the stock pen only for the live DC. Each Polyline
    // consumes a fully initialized prefix before the array is reused.
    unsafe {
        let pen = SelectObject(dc, GetStockObject(DC_PEN));
        let old = SetDCPenColor(dc, color);
        for mark in &line.spelling {
            let mut x = (mark.x.round() as i32).max(0);
            let end = ((mark.x + mark.width).round() as i32).min(width);
            while x < end {
                let mut n = 0;
                loop {
                    points[n] = POINT {
                        x,
                        y: y + if n % 2 == 0 { 0 } else { amplitude },
                    };
                    n += 1;
                    if n == points.len() || x == end {
                        break;
                    }
                    x = (x + amplitude).min(end);
                }
                for _ in 0..px {
                    Polyline(dc, points.as_ptr(), n as i32);
                    if px > 1 {
                        for p in &mut points[..n] {
                            p.y += 1;
                        }
                    }
                }
            }
        }
        SetDCPenColor(dc, old);
        SelectObject(dc, pen);
    }
}

/// Paint the language in the remaining width, measured with the actual UI
/// font. Keep Copy's visible bounds identical to its hit area.
fn paint_code_header(
    dc: HDC,
    left: i32,
    copy: RECT,
    language: &str,
    copied: bool,
    palette: Palette,
) {
    use windows_sys::Win32::Graphics::Gdi::{
        DrawTextW, DT_CENTER, DT_END_ELLIPSIS, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
    };
    let text = |mut rect: RECT, value: &str, color: Color| {
        let units: Vec<u16> = value.encode_utf16().collect();
        // SAFETY: the immutable text lives through DrawText. No flag
        // permits mutation and DrawText clips to this control's rectangle.
        unsafe {
            SetTextColor(dc, colorref(color));
            DrawTextW(
                dc,
                units.as_ptr(),
                units.len() as i32,
                &mut rect,
                DT_CENTER | DT_END_ELLIPSIS | DT_NOPREFIX | DT_SINGLELINE | DT_VCENTER,
            );
        }
    };
    let height = (copy.bottom - copy.top).max(1);
    let pad = (height / 3).max(2);
    let outline = if palette == Palette::HIGH_CONTRAST {
        palette.text
    } else {
        palette.surfaces().code_border
    };
    let (fill, ink, border) = if copied {
        (palette.link, palette.background, palette.link)
    } else {
        (palette.background, palette.link, outline)
    };
    rounded(dc, copy, (height / 2).max(2), fill, border);
    text(copy, if copied { "Copied" } else { "Copy" }, ink);
    let right = copy.left - pad;
    let budget = right - left - 2 * pad;
    if !language.is_empty() && budget > pad {
        let width = text_width(dc, language).clamp(0, budget);
        let mut label = RECT {
            left: right - width - 2 * pad,
            right,
            ..copy
        };
        rounded(dc, label, height, palette.background, outline);
        label.left += pad;
        label.right -= pad;
        text(label, language, palette.text);
    }
}

/// Stock brushes and pens keep rounded controls allocation-free. Restore
/// both objects and DC colors before giving control back to the text sink.
fn rounded(dc: HDC, rect: RECT, diameter: i32, fill: Color, stroke: Color) {
    use windows_sys::Win32::Graphics::Gdi::{GetGraphicsMode, GM_ADVANCED};
    if rect.left >= rect.right || rect.top >= rect.bottom {
        return;
    }
    // SAFETY: the caller supplies the live paint DC. Stock objects are borrowed.
    unsafe {
        // The DirectWrite memory DC may use GM_ADVANCED, which includes
        // the bottom and right edges. Keep the same half-open bounds as
        // FillRect and the damage bands on either graphics mode.
        let edge = i32::from(GetGraphicsMode(dc) == GM_ADVANCED);
        let old_brush = SelectObject(dc, GetStockObject(DC_BRUSH));
        let old_pen = SelectObject(dc, GetStockObject(DC_PEN));
        let old_fill = SetDCBrushColor(dc, colorref(fill));
        let old_line = SetDCPenColor(dc, colorref(stroke));
        RoundRect(
            dc,
            rect.left,
            rect.top,
            rect.right - edge,
            rect.bottom - edge,
            diameter,
            diameter,
        );
        SetDCPenColor(dc, old_line);
        SetDCBrushColor(dc, old_fill);
        SelectObject(dc, old_pen);
        SelectObject(dc, old_brush);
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

/// Width of `text` in the font currently selected into `dc`.
fn text_width(dc: HDC, text: &str) -> i32 {
    let units: Vec<u16> = text.encode_utf16().collect();
    label::measure(dc, &units)
}

/// A NUL-terminated UTF-16 string for the Win32 `W` APIs.
pub(crate) fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_labels_keep_whole_clusters_and_fit_selected_font_at_every_budget() {
        for dpi in [96, 144, 192] {
            let family = GdiFont::new_for_dpi(dpi, 16.).unwrap();
            let dc = family.inner.ui().dc;
            let mut slot = label::Slot::default();
            for sample in [
                "Settings",
                "File name — 매일 기록.md",
                "cafe\u{301} 한글.md",
                "👩‍💻 at work",
                "C:/🇨🇦/👍🏽.txt",
                "AVATAR 123.456 — xyz",
                "שפה العربية",
                "one two three",
                "",
            ] {
                let full = text_width(dc, sample);
                let prefixes: Vec<_> = kern_core::buffer::grapheme_starts(sample)
                    .map(|n| {
                        let value = format!("{}…", &sample[..n]);
                        (text_width(dc, &value), value)
                    })
                    .collect();
                for budget in -1..=full + 1 {
                    let label = slot.get(dc, sample, budget);
                    let actual = label.text();
                    assert_eq!(label.width, text_width(dc, &actual));
                    assert!(label.width <= budget.max(0));
                    let expected = if full <= budget {
                        sample
                    } else {
                        prefixes
                            .iter()
                            .rev()
                            .find(|(w, _)| *w <= budget)
                            .map_or("", |(_, candidate)| candidate.as_str())
                    };
                    assert_eq!(actual, expected, "dpi={dpi} width={budget} input={sample}");
                    assert_eq!(slot.get(dc, sample, budget).text(), expected);
                }
            }
        }
    }

    #[test]
    fn formula_font_covers_subscripts_and_matches_the_painted_advance() {
        use windows_sys::Win32::Graphics::Gdi::{GetGlyphIndicesW, GGI_MARK_NONEXISTING_GLYPHS};

        // Consolas on Windows 11 is missing several letters in the paths
        // T_{open}, T_{parse} and T_{paint} in readme-showcase.md.
        let text = "Tₒₚₑₙ + Tₚₐᵣₛₑ + Tₚₐᵢₙₜ  ₐₑₕᵢⱼₖₗₘₙₒₚᵣₛₜᵤᵥₓ  x² √π";
        let units: Vec<_> = text.encode_utf16().collect();
        let mut glyphs = vec![0; units.len()];
        for dpi in [96, 144, 192] {
            let family = GdiFont::new_for_dpi(dpi, 16.0).unwrap();
            let metrics = family.metrics();
            for heading in [0, 1] {
                let style = ShapeStyle {
                    heading,
                    bold: heading != 0,
                    ..ShapeStyle::from_set(kern_core::StyleSet::MATH)
                };
                let scaled = family.inner.for_shape(style);
                let variant = match (style.bold, formula_face()) {
                    (true, FALLBACK_FORMULA) => Variant::BoldItalic,
                    (true, _) => Variant::Bold,
                    (false, FALLBACK_FORMULA) => Variant::Italic,
                    (false, _) => Variant::Regular,
                };
                let measured = metrics.shape_styled(text, style);
                assert!(measured.is_valid_for(text));
                assert!(
                    measured.clusters.len() >= 30,
                    "long formulas need wrap opportunities"
                );
                let unicode = metrics.shape_styled("x+𝔸+y+e\u{301}", style);
                assert!(unicode.is_valid_for("x+𝔸+y+e\u{301}"));
                assert!(unicode.clusters.len() >= 5);
                // SAFETY: select the same font as the painter into a separate
                // private DC and restore the original handle before deletion.
                let (count, painted) = unsafe {
                    let dc = CreateCompatibleDC(std::ptr::null_mut());
                    assert!(!dc.is_null());
                    let previous = SelectObject(dc, scaled.variants[variant.index()]);
                    let count = GetGlyphIndicesW(
                        dc,
                        units.as_ptr(),
                        units.len() as i32,
                        glyphs.as_mut_ptr(),
                        GGI_MARK_NONEXISTING_GLYPHS,
                    );
                    let painted = text_width(dc, text);
                    SelectObject(dc, previous);
                    DeleteDC(dc);
                    (count, painted)
                };
                assert_eq!(count as usize, units.len());
                let missing: String = text
                    .chars()
                    .zip(&glyphs)
                    .filter_map(|(ch, &glyph)| (glyph == u16::MAX).then_some(ch))
                    .collect();
                assert!(missing.is_empty(), "missing GDI formula glyphs {missing}");
                assert!(painted > 0);
                assert_eq!(measured.advance, painted as f32);
            }
        }
    }

    #[test]
    fn straight_connectors_paint_arrowheads_only_when_directed() {
        use crate::DiagramEdgePaint;
        use kern_layout::Point;
        use windows_sys::Win32::Graphics::Gdi::{CreateBitmap, GetPixel};

        // Render two parallel strokes into a private bitmap. The ends of
        // the two-point paths have identical geometry except for the arrow.
        let brushes = GdiBrushes::new(&Palette::LIGHT).expect("diagram brushes");
        let diagram = DiagramPaint {
            rect: kern_view::Rect::new(0.0, 0.0, 48.0, 32.0),
            nodes: vec![],
            labels: vec![],
            edges: [(8.0, true), (24.0, false)]
                .into_iter()
                .map(|(y, arrow)| DiagramEdgePaint {
                    points: vec![Point::new(4.0, y), Point::new(44.0, y)],
                    arrow,
                    dotted: false,
                    thick: false,
                })
                .collect(),
        };
        // SAFETY: this thread owns both handles. Restore the original
        // selection before deleting the bitmap and checking the pixels.
        let wings = unsafe {
            let dc = CreateCompatibleDC(std::ptr::null_mut());
            assert!(!dc.is_null());
            let bitmap = CreateBitmap(48, 32, 1, 32, std::ptr::null());
            assert!(!bitmap.is_null());
            let previous = SelectObject(dc, bitmap);
            FillRect(dc, &pixel_rect(diagram.rect), brushes.background);
            draw_diagram(dc, &diagram, &brushes);
            let ink =
                |y| (36..44).any(|x| GetPixel(dc, x, y) == colorref(Palette::LIGHT.diagram_edge));
            let wings = [ink(6), ink(8), ink(10), ink(22), ink(24), ink(26)];
            SelectObject(dc, previous);
            DeleteObject(bitmap);
            DeleteDC(dc);
            wings
        };
        assert_eq!(wings, [true, true, true, false, true, false]);
    }

    #[test]
    fn fallback_measures_and_draws_with_the_same_scaled_heading_family() {
        for dpi in [96, 144, 192] {
            let family = GdiFont::new_for_dpi(dpi, 16.0).expect("create font");
            let metrics = family.metrics();
            let style = ShapeStyle {
                heading: 1,
                ..ShapeStyle::BOLD
            };
            let font = family.inner.for_shape(style);
            assert!(Rc::ptr_eq(font, family.inner.for_shape(style)));
            let width = metrics.shape_styled("Kern", style).advance;
            assert_eq!(width, metrics.advance_styled('K', style) * 4.0);
            assert!(width > metrics.shape("Kern").advance);
            assert!(
                font.text_metrics[Variant::Bold.index()].tmHeight
                    > family.inner.text_metrics[Variant::Bold.index()].tmHeight
            );
        }
    }
}
