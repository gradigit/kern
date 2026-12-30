//! The DirectWrite backend: shaped text metrics and text painting, with a GDI
//! fallback.
//!
//! [`DirectWriteMetrics`] implements [`TextMetrics`] over
//! `IDWriteFactory`/`IDWriteTextFormat`/`IDWriteTextLayout`: a run is shaped by
//! creating one layout at the run's style format, reading
//! `GetClusterMetrics` and converting the UTF-16 cluster map through
//! [`shaped_run_from_clusters`](crate::dwrite::shaped_run_from_clusters). The
//! line height and baseline come from the layout's line metrics, so they are
//! the numbers DirectWrite itself would draw with.
//!
//! [`DwriteTextSink`] is the painter half: inside the GDI painter it draws one
//! line's text through an `IDWriteBitmapRenderTarget`. The editor paints
//! the entire GDI frame in its memory DC and presents once. A caller using
//! a separate surface can still paint by copying one line band at a time.
//! Every run keeps the x the layout
//! measured it at, so the caret and selection geometry stay the layout's.
//!
//! Fallback policy: [`platform_metrics`] tries DirectWrite first and, on any
//! failure (COM initialization, factory creation, font or format creation, or
//! a missing GDI interop/rendering parameters without which text could not be
//! painted), falls back to the GDI metrics - and reports which path is active
//! through [`FallbackMetrics::path`] and the `KERN_RENDER_LOG` file. The
//! backend is chosen once for both measuring and painting: while DirectWrite
//! is active every measurement is DirectWrite, never GDI, so a line is never
//! laid out by one engine and painted by the other. A paint-time failure
//! (render target or layout creation) degrades that line to GDI text; the
//! target is then released so the next attempt rebuilds it.

mod raster;

use std::cell::{OnceCell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::io::Write as _;
use std::rc::Rc;

use kern_core::WidgetKind;
use kern_layout::{ShapeStyle, ShapedRun, TextMetrics};
use windows::core::{implement, BOOL, PCWSTR};
use windows::Win32::Foundation::COLORREF;
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteBitmapRenderTarget, IDWriteFactory, IDWriteFontCollection,
    IDWriteGdiInterop, IDWriteRenderingParams, IDWriteTextFormat, IDWriteTextLayout,
    IDWriteTextRenderer, IDWriteTextRenderer_Impl, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_ITALIC, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_GLYPH_RUN, DWRITE_GLYPH_RUN_DESCRIPTION, DWRITE_LINE_METRICS, DWRITE_MEASURING_MODE,
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_READING_DIRECTION_RIGHT_TO_LEFT, DWRITE_STRIKETHROUGH,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_METRICS,
    DWRITE_UNDERLINE, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Gdi::{BitBlt, HDC, SRCCOPY};
use windows_sys::Win32::Graphics::Gdi::HDC as SysHdc;

use crate::config::{Config, FontDesign};
use crate::dwrite::{shaped_run_from_clusters, DwriteCluster};
use crate::gdi::{colorref, wide, GdiFont, GdiMetrics, LineTextSink};
use crate::metrics::{ConfigMetrics, TabbedMetrics};
use crate::paint::{Color, LinePaint, Style};
use crate::text_backend::{attempt, TextPath};
use crate::theme::Palette;

/// The proportional UI face.
const PROPORTIONAL_FAMILY: &str = crate::config::DEFAULT_FONT_FAMILY;
/// The monospace code face.
const MONOSPACE_FAMILY: &str = "Consolas";

/// Environment variable naming the file the active text backend is reported
/// to (appended one line per (re)selection).
pub const RENDER_LOG_ENV: &str = "KERN_RENDER_LOG";

/// Environment variable that forces a text backend: `gdi` disables
/// DirectWrite, anything else (or unset) tries it first.
///
/// The switch exists so a broken DirectWrite driver can be escaped without a
/// rebuild, and so an A/B of the two backends runs the same binary.
pub const TEXT_BACKEND_ENV: &str = "KERN_TEXT_BACKEND";

/// A generous layout bound: runs never wrap in this backend (the layout engine
/// decides wrapping), so the only limit is avoiding `f32::MAX` arithmetic.
const LAYOUT_LIMIT: f32 = 1.0e6;

// A layout owns its UTF-16 source and glyph data. Bound both the count
// (short runs) and the input volume (CJK, pasted text, long paragraphs).
// Lifetime is tied to a single font / DPI instance. Nothing crosses threads.
const MAX_LAYOUTS: usize = 768;
const MAX_LAYOUT_BYTES: usize = 96 * 1024;
const MAX_CACHED_RUN: usize = 2048;

struct TextLayout {
    raw: IDWriteTextLayout,
    paint_metrics: OnceCell<(f32, f32, f32)>,
}

impl TextLayout {
    fn paint_geometry(&self) -> Option<(f32, f32, f32)> {
        if let Some(metrics) = self.paint_metrics.get() {
            return Some(*metrics);
        }
        let baseline = layout_baseline(&self.raw)?;
        let mut metrics = DWRITE_TEXT_METRICS::default();
        // SAFETY: the out pointer is valid and the cached layout is live.
        unsafe { self.raw.GetMetrics(&mut metrics) }.ok()?;
        // DirectWrite aligns the ink box. A trailing space on an RTL
        // run extends to its physical left, outside that box. Account for
        // this advance so that spaces remain between adjacent styled runs.
        let advance = metrics.widthIncludingTrailingWhitespace;
        let measured = (baseline, advance, (advance - metrics.width).max(0.));
        let _ = self.paint_metrics.set(measured);
        Some(measured)
    }
}

#[derive(Default)]
struct LayoutCache {
    entries: HashMap<ShapeStyle, HashMap<Rc<str>, Rc<TextLayout>>>,
    order: VecDeque<(ShapeStyle, Rc<str>)>,
    bytes: usize,
}

impl LayoutCache {
    fn get(&self, style: ShapeStyle, text: &str) -> Option<Rc<TextLayout>> {
        self.entries.get(&style)?.get(text).cloned()
    }

    fn insert(&mut self, style: ShapeStyle, text: &str, layout: Rc<TextLayout>) {
        if text.len() > MAX_CACHED_RUN || self.get(style, text).is_some() {
            return;
        }
        while self.order.len() >= MAX_LAYOUTS || self.bytes + text.len() > MAX_LAYOUT_BYTES {
            let (old_style, old) = self.order.pop_front().expect("cache is nonempty");
            self.entries
                .get_mut(&old_style)
                .expect("cached style")
                .remove(&old);
            self.bytes -= old.len();
        }
        let key: Rc<str> = text.into();
        self.entries
            .entry(style)
            .or_default()
            .insert(key.clone(), layout);
        self.order.push_back((style, key));
        self.bytes += text.len();
    }
}

/// The DirectWrite factory and the per-style formats/caches built on it.
///
/// Shared through `Rc` by every metrics and painter copy: the formats are
/// created once per style and the line metrics are measured once, so a copy
/// never disagrees with the original.
struct DwriteText {
    factory: IDWriteFactory,
    /// The GDI interop for the bitmap render target. Required: a backend that
    /// cannot paint is not selected at all, so the reported path is the
    /// painted one.
    gdi_interop: IDWriteGdiInterop,
    /// Rendering parameters for `DrawGlyphRun`. Required for the same reason.
    rendering_params: IDWriteRenderingParams,
    formats: RefCell<HashMap<ShapeStyle, IDWriteTextFormat>>,
    layouts: RefCell<LayoutCache>,
    line_height: f32,
    ascent: f32,
    dpi: u32,
    font_size: f32,
    family: String,
    /// The font size in device pixels (`font_size` scaled to `dpi`).
    pixels: f32,
}

impl DwriteText {
    /// Create the backend for `dpi`, or `None` when COM or DirectWrite cannot
    /// be initialized.
    ///
    /// # Safety
    ///
    /// COM must be initialized on this thread (the host calls
    /// `CoInitializeEx` at startup); DirectWrite creation is otherwise plain
    /// COM.
    fn new(dpi: u32, font_size: f32) -> Option<Self> {
        Self::with_family(dpi, font_size, PROPORTIONAL_FAMILY, FontDesign::System)
    }

    fn with_family(dpi: u32, font_size: f32, family: &str, design: FontDesign) -> Option<Self> {
        // SAFETY: DWrite creation is a plain COM call with no Rust-side
        // preconditions; every returned object is owned by the result.
        unsafe {
            let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok()?;
            // Both are required: without them text could be measured by
            // DirectWrite and painted by GDI, a hybrid the fallback policy
            // forbids. A host without them gets the whole GDI backend.
            let gdi_interop = factory.GetGdiInterop().ok()?;
            let rendering_params = factory.CreateRenderingParams().ok()?;
            let pixels =
                crate::paint::scale_for_dpi(font_size.round().max(1.0) as i32, dpi).max(1) as f32;
            // Resolve before creating formats. An unknown family is otherwise
            // silently substituted by DirectWrite. Skip enumeration entirely
            // for the default design and reuse one collection for fallbacks.
            let mut collection = None;
            let family = design.resolve(family, |face| {
                if collection.is_none()
                    && factory
                        .GetSystemFontCollection(&mut collection, false)
                        .is_err()
                {
                    return false;
                }
                let Some(fonts) = &collection else {
                    return false;
                };
                let mut index = 0;
                let mut found = windows::core::BOOL::default();
                fonts
                    .FindFamilyName(PCWSTR(wide(face).as_ptr()), &mut index, &mut found)
                    .is_ok()
                    && found.as_bool()
            });
            let regular = create_format(&factory, ShapeStyle::REGULAR, pixels, family)?;
            let (line_height, ascent) = vertical_metrics(&factory, &regular)?;
            let mut formats = HashMap::new();
            formats.insert(ShapeStyle::REGULAR, regular);
            Some(Self {
                factory,
                gdi_interop,
                rendering_params,
                formats: RefCell::new(formats),
                layouts: RefCell::default(),
                line_height,
                ascent,
                dpi,
                font_size,
                family: family.to_owned(),
                pixels,
            })
        }
    }

    /// The text format of `style`, created on first use.
    fn format(&self, style: ShapeStyle) -> Option<IDWriteTextFormat> {
        if let Some(format) = self.formats.borrow().get(&style) {
            return Some(format.clone());
        }
        // SAFETY: format creation is a plain COM call; the result is cached
        // and owns its object.
        let format = unsafe {
            create_format(
                &self.factory,
                style,
                self.pixels * style.scale(),
                &self.family,
            )
        }?;
        self.formats.borrow_mut().insert(style, format.clone());
        Some(format)
    }

    /// One text layout of `text` at `style`, or `None` when the format or the
    /// layout cannot be created.
    fn layout(&self, text: &str, style: ShapeStyle) -> Option<Rc<TextLayout>> {
        if text.len() <= MAX_CACHED_RUN {
            if let Some(layout) = self.layouts.borrow().get(style, text) {
                return Some(layout);
            }
        }
        let format = self.format(style)?;
        let units: Vec<u16> = text.encode_utf16().collect();
        // SAFETY: the units and format are live for the call; the layout owns
        // its own copy of the text.
        let raw = unsafe {
            self.factory
                .CreateTextLayout(&units, &format, LAYOUT_LIMIT, LAYOUT_LIMIT)
        }
        .ok()?;
        let layout = Rc::new(TextLayout {
            raw,
            paint_metrics: OnceCell::new(),
        });
        self.layouts
            .borrow_mut()
            .insert(style, text, layout.clone());
        Some(layout)
    }

    /// The layout's cluster metrics as the shared conversion's input.
    fn clusters(layout: &IDWriteTextLayout) -> Option<Vec<DwriteCluster>> {
        let mut count = 0u32;
        // SAFETY: a null buffer asks for the count only. DirectWrite answers
        // E_NOT_SUFFICIENT_BUFFER on that query but still fills the count, so
        // only the count is trusted here.
        let _ = unsafe { layout.GetClusterMetrics(None, &mut count) };
        if count == 0 {
            return Some(Vec::new());
        }
        let mut metrics = vec![
                windows::Win32::Graphics::DirectWrite::DWRITE_CLUSTER_METRICS::default();
                count as usize
            ];
        // SAFETY: the buffer is exactly the reported count.
        unsafe { layout.GetClusterMetrics(Some(&mut metrics), &mut count) }.ok()?;
        metrics.truncate(count as usize);
        Some(
            metrics
                .iter()
                .map(|metric| DwriteCluster::new(metric.length, metric.width))
                .collect(),
        )
    }

    /// Shape `text` at `style`, or `None` when COM fails or the cluster map is
    /// not convertible (a corrupt map, RTL visual order without a bidi level).
    fn try_shape(&self, text: &str, style: ShapeStyle) -> Option<ShapedRun> {
        let layout = self.layout(text, style)?;
        let clusters = Self::clusters(&layout.raw)?;
        let run = shaped_run_from_clusters(&clusters, text).ok()?;
        run.is_valid_for(text).then_some(run)
    }

    /// Shape `text` at `style` for a single char's advance.
    fn try_advance(&self, ch: char, style: ShapeStyle) -> Option<f32> {
        if ch.is_control() {
            // Layout handles tabs and controls itself, exactly like the mock.
            return Some(0.0);
        }
        let mut buffer = [0u8; 4];
        self.try_shape(ch.encode_utf8(&mut buffer), style)
            .map(|run| run.advance)
    }

    /// The per-char fallback: one cluster per char, advances from
    /// [`try_advance`](Self::try_advance) (zero when even that fails).
    fn shape_fallback(&self, text: &str, style: ShapeStyle) -> ShapedRun {
        let clusters = text.char_indices().map(|(offset, ch)| {
            (
                offset..offset + ch.len_utf8(),
                self.try_advance(ch, style).unwrap_or(0.0),
            )
        });
        ShapedRun::from_clusters(clusters)
    }

    /// A digest of everything that decides this backend's measurements: equal
    /// digests promise equal advances and line metrics.
    fn fingerprint(&self) -> u64 {
        let mut hash = u64::from(self.dpi);
        for byte in self.family.bytes() {
            hash = hash
                .wrapping_mul(0x0000_0100_0000_01b3)
                .wrapping_add(u64::from(byte));
        }
        for bits in [self.font_size, self.pixels, self.line_height, self.ascent] {
            hash = hash
                .wrapping_mul(0x0000_0100_0000_01b3)
                .wrapping_add(u64::from(bits.to_bits()));
        }
        hash
    }
}

fn shape_family(style: ShapeStyle, body_family: &str) -> &str {
    if style.math_panel {
        crate::gdi::formula_face()
    } else if style.math {
        PROPORTIONAL_FAMILY
    } else if style.monospace {
        MONOSPACE_FAMILY
    } else {
        body_family
    }
}

/// Create the DirectWrite format of `style` at `pixels` device pixels.
///
/// # Safety
///
/// Plain COM calls; no Rust-side preconditions.
unsafe fn create_format(
    factory: &IDWriteFactory,
    style: ShapeStyle,
    pixels: f32,
    body_family: &str,
) -> Option<IDWriteTextFormat> {
    let family = wide(shape_family(style, body_family));
    let locale = wide("");
    let weight = if style.bold {
        DWRITE_FONT_WEIGHT_BOLD
    } else if style.math && !style.math_panel {
        DWRITE_FONT_WEIGHT_MEDIUM
    } else {
        DWRITE_FONT_WEIGHT_NORMAL
    };
    let italic = if style.math {
        style.math_panel && crate::gdi::math_italic()
    } else {
        style.italic
    };
    let slant = if italic {
        DWRITE_FONT_STYLE_ITALIC
    } else {
        DWRITE_FONT_STYLE_NORMAL
    };
    // SAFETY: the wide strings live for the calls and every result is
    // checked.
    unsafe {
        let format = factory
            .CreateTextFormat(
                PCWSTR(family.as_ptr()),
                None::<&IDWriteFontCollection>,
                weight,
                slant,
                DWRITE_FONT_STRETCH_NORMAL,
                pixels,
                PCWSTR(locale.as_ptr()),
            )
            .ok()?;
        format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP).ok()?;
        if style.rtl {
            // A run's x is its physical left boundary, including RTL
            // whitespace. Align the ink to zero and offset for trailing spaces when drawing.
            format
                .SetReadingDirection(DWRITE_READING_DIRECTION_RIGHT_TO_LEFT)
                .ok()?;
            format
                .SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING)
                .ok()?;
        } else {
            format
                .SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING)
                .ok()?;
        }
        format
            .SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR)
            .ok()?;
        Some(format)
    }
}

/// The line height and baseline of `format`, from the line metrics of a
/// sample layout (one line: no wrapping, no newline).
///
/// # Safety
///
/// Plain COM calls; no Rust-side preconditions.
unsafe fn vertical_metrics(
    factory: &IDWriteFactory,
    format: &IDWriteTextFormat,
) -> Option<(f32, f32)> {
    let sample: Vec<u16> = "Mg".encode_utf16().collect();
    // SAFETY: the sample and format are live for the call.
    let layout =
        unsafe { factory.CreateTextLayout(&sample, format, LAYOUT_LIMIT, LAYOUT_LIMIT) }.ok()?;
    let mut line = [DWRITE_LINE_METRICS::default()];
    let mut count = 0u32;
    // SAFETY: the buffer is the requested size.
    unsafe { layout.GetLineMetrics(Some(&mut line), &mut count) }.ok()?;
    let first = line.first()?;
    let height = if first.height.is_finite() && first.height > 0.0 {
        first.height
    } else {
        1.0
    };
    let ascent = if first.baseline.is_finite() && first.baseline > 0.0 {
        first.baseline.min(height)
    } else {
        // Degenerate metrics must not give a baseline above the line.
        height * 0.8
    };
    Some((height, ascent))
}

/// The first line's baseline of `layout`, in the layout's units.
///
/// This is the ascent DirectWrite actually draws `layout`'s text with - it
/// grows with font fallback (a CJK or emoji run's face can be taller than the
/// format's) - so the painter shifts the layout by it instead of by a cached
/// per-format value.
fn layout_baseline(layout: &IDWriteTextLayout) -> Option<f32> {
    let mut line = [DWRITE_LINE_METRICS::default()];
    let mut count = 0u32;
    // SAFETY: the buffer is the requested size.
    unsafe { layout.GetLineMetrics(Some(&mut line), &mut count) }.ok()?;
    let first = line.first()?;
    (first.baseline.is_finite() && first.baseline > 0.0).then_some(first.baseline)
}

/// [`TextMetrics`] over DirectWrite.
///
/// A failed COM measurement measures zero (`advance_styled`) or an
/// all-zero-advance run (`shape_styled`): this type never panics and never
/// silently substitutes another engine. The platform stack wraps it in
/// [`FallbackMetrics`], which is the supported entry point - the whole backend
/// is GDI when DirectWrite cannot be created at all.
#[derive(Clone)]
pub struct DirectWriteMetrics {
    text: Rc<DwriteText>,
}

impl DirectWriteMetrics {
    /// Create the backend for `dpi` at `font_size` logical pixels, or `None`
    /// when COM or DirectWrite cannot be initialized.
    pub fn new(dpi: u32, font_size: f32) -> Option<Self> {
        DwriteText::new(dpi, font_size).map(|text| Self {
            text: Rc::new(text),
        })
    }

    fn with_family(dpi: u32, font_size: f32, family: &str, design: FontDesign) -> Option<Self> {
        DwriteText::with_family(dpi, font_size, family, design).map(|text| Self {
            text: Rc::new(text),
        })
    }

    /// The DPI the formats are scaled to.
    pub fn dpi(&self) -> u32 {
        self.text.dpi
    }

    /// The logical font size the formats were created from.
    pub fn font_size(&self) -> f32 {
        self.text.font_size
    }

    /// The font size in device pixels.
    pub fn pixels(&self) -> f32 {
        self.text.pixels
    }

    /// The family `style` shapes with.
    pub fn family(&self, style: ShapeStyle) -> &str {
        shape_family(style, &self.text.family)
    }

    /// The path these metrics measure through: always DirectWrite.
    pub fn path(&self) -> TextPath {
        TextPath::DirectWrite
    }

    /// The GDI interop used to create paint targets.
    fn gdi_interop(&self) -> &IDWriteGdiInterop {
        &self.text.gdi_interop
    }

    /// The rendering parameters for glyph painting.
    fn rendering_params(&self) -> &IDWriteRenderingParams {
        &self.text.rendering_params
    }

    /// The widget placeholder's width, or `None` when DirectWrite cannot
    /// measure it (the caller then falls back to GDI).
    fn try_widget_advance(&self, _widget: &WidgetKind) -> Option<f32> {
        let placeholder = self.text.try_advance('\u{FFFC}', ShapeStyle::REGULAR)?;
        let space = self.text.try_advance(' ', ShapeStyle::REGULAR)?;
        Some(placeholder.max(space * 2.0))
    }
}

impl std::fmt::Debug for DirectWriteMetrics {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DirectWriteMetrics")
            .field("dpi", &self.text.dpi)
            .field("font_size", &self.text.font_size)
            .field("line_height", &self.text.line_height)
            .field("ascent", &self.text.ascent)
            .finish()
    }
}

impl TextMetrics for DirectWriteMetrics {
    fn advance(&self, ch: char) -> f32 {
        self.advance_styled(ch, ShapeStyle::REGULAR)
    }

    fn advance_styled(&self, ch: char, style: ShapeStyle) -> f32 {
        self.text.try_advance(ch, style).unwrap_or(0.0)
    }

    fn widget_advance(&self, widget: &WidgetKind) -> f32 {
        // A widget is an inline object: the placeholder's width, at least two
        // spaces, like the GDI backend; zero only when even that cannot be
        // measured (the fallback wrapper substitutes GDI then).
        self.try_widget_advance(widget).unwrap_or(0.0)
    }

    fn line_height(&self) -> f32 {
        self.text.line_height
    }

    fn ascent(&self) -> f32 {
        self.text.ascent
    }

    fn shape(&self, text: &str) -> ShapedRun {
        self.shape_styled(text, ShapeStyle::REGULAR)
    }

    fn shape_styled(&self, text: &str, style: ShapeStyle) -> ShapedRun {
        self.text
            .try_shape(text, style)
            .unwrap_or_else(|| self.text.shape_fallback(text, style))
    }

    fn fingerprint(&self) -> Option<u64> {
        Some(self.text.fingerprint())
    }
}

/// The Windows metrics backend: DirectWrite when it initialized, GDI
/// otherwise.
///
/// This is the value inside [`PlatformMetrics`](crate::PlatformMetrics): the
/// app always has one, and [`path`](Self::path) says which backend answered.
///
/// The backend is chosen once: while DirectWrite is active every measurement
/// is DirectWrite (shaped, or per-char for a map the UTF-16 converter rejects),
/// never GDI, so a line is never laid out by one engine and painted by the
/// other. GDI is the whole-backend fallback, not a per-run one.
#[derive(Clone)]
pub struct FallbackMetrics {
    gdi: GdiMetrics,
    dwrite: Option<DirectWriteMetrics>,
    /// `KERN_TEXT_BACKEND=gdi` was set: the escape hatch stays in force for
    /// the process lifetime, settings changes included.
    forced_gdi: bool,
}

impl FallbackMetrics {
    /// The backend in use: DirectWrite only when it can both measure and
    /// paint, so this describes what is actually drawn.
    pub fn path(&self) -> TextPath {
        match self.dwrite {
            Some(_) => TextPath::DirectWrite,
            None => TextPath::Gdi,
        }
    }

    /// Whether the GDI path was forced by [`TEXT_BACKEND_ENV`].
    pub fn forced_gdi(&self) -> bool {
        self.forced_gdi
    }

    /// The GDI family (the painter's chrome font, and the text font when the
    /// fallback is active).
    pub fn gdi_font(&self) -> GdiFont {
        self.gdi.font()
    }

    /// The DirectWrite backend, when it is active.
    pub fn dwrite(&self) -> Option<&DirectWriteMetrics> {
        self.dwrite.as_ref()
    }
}

impl std::fmt::Debug for FallbackMetrics {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FallbackMetrics")
            .field("path", &self.path())
            .field("forced_gdi", &self.forced_gdi)
            .field("dwrite", &self.dwrite)
            .finish_non_exhaustive()
    }
}

impl TextMetrics for FallbackMetrics {
    fn advance(&self, ch: char) -> f32 {
        self.advance_styled(ch, ShapeStyle::REGULAR)
    }

    fn advance_styled(&self, ch: char, style: ShapeStyle) -> f32 {
        match &self.dwrite {
            Some(dwrite) => dwrite.advance_styled(ch, style),
            None => self.gdi.advance_styled(ch, style),
        }
    }

    fn widget_advance(&self, widget: &WidgetKind) -> f32 {
        match &self.dwrite {
            Some(dwrite) => dwrite
                .try_widget_advance(widget)
                .unwrap_or_else(|| self.gdi.widget_advance(widget)),
            None => self.gdi.widget_advance(widget),
        }
    }

    fn line_height(&self) -> f32 {
        match &self.dwrite {
            Some(dwrite) => dwrite.line_height(),
            None => self.gdi.line_height(),
        }
    }

    fn ascent(&self) -> f32 {
        match &self.dwrite {
            Some(dwrite) => dwrite.ascent(),
            None => self.gdi.ascent(),
        }
    }

    fn shape(&self, text: &str) -> ShapedRun {
        self.shape_styled(text, ShapeStyle::REGULAR)
    }

    fn shape_styled(&self, text: &str, style: ShapeStyle) -> ShapedRun {
        match &self.dwrite {
            // The DWrite backend itself degrades to per-char DWrite for a map
            // it cannot convert; it never switches engine mid-line.
            Some(dwrite) => dwrite.shape_styled(text, style),
            None => self.gdi.shape_styled(text, style),
        }
    }

    fn fingerprint(&self) -> Option<u64> {
        let gdi = self.gdi.fingerprint()?;
        let (path, dwrite) = match &self.dwrite {
            Some(dwrite) => (1u64, dwrite.text.fingerprint()),
            None => (0u64, 0u64),
        };
        Some(
            gdi.wrapping_mul(0x0000_0100_0000_01b3)
                .wrapping_add(dwrite)
                .wrapping_mul(2)
                .wrapping_add(path),
        )
    }
}

impl ConfigMetrics for FallbackMetrics {
    /// A settings change rebuilds the GDI font at the configured size and
    /// retries DirectWrite at the same DPI (unless the GDI path was forced);
    /// a failed retry keeps the GDI path.
    ///
    /// The new backend is reported to the render log: a settings change can
    /// change the active path, so the log must not keep the old line.
    fn with_config(&self, config: &Config) -> Option<Self> {
        let gdi = self.gdi.with_font_size(config.font_size)?;
        let dpi = gdi.font().dpi();
        let dwrite = if self.forced_gdi {
            None
        } else {
            attempt(|| {
                DirectWriteMetrics::with_family(
                    dpi,
                    config.font_size,
                    &config.font_family,
                    config.font_design,
                )
            })
            .into_primary()
        };
        let configured = Self {
            gdi,
            dwrite,
            forced_gdi: self.forced_gdi,
        };
        report_backend(&configured);
        Some(configured)
    }
}

impl ConfigMetrics for kern_view::CachingMetrics<FallbackMetrics> {
    /// A settings change rebuilds the inner backend; the cache starts empty
    /// because every key belongs to the old formats.
    fn with_config(&self, config: &Config) -> Option<Self> {
        self.inner()
            .with_config(config)
            .map(kern_view::CachingMetrics::new)
    }
}

/// The platform metrics stack: tab stops over a cache over the
/// DirectWrite-with-GDI-fallback backend.
///
/// [`TEXT_BACKEND_ENV`]`=gdi` forces the GDI path (the same binary can then be
/// A/B compared); otherwise DirectWrite is tried and any failure falls back.
pub fn platform_metrics(
    font: &GdiFont,
    tab_width: usize,
) -> TabbedMetrics<kern_view::CachingMetrics<FallbackMetrics>> {
    platform_metrics_for(font, tab_width, PROPORTIONAL_FAMILY, FontDesign::System)
}

/// Build the document metrics at startup or after a monitor change.
pub(crate) fn platform_metrics_for(
    font: &GdiFont,
    tab_width: usize,
    family: &str,
    design: FontDesign,
) -> TabbedMetrics<kern_view::CachingMetrics<FallbackMetrics>> {
    let gdi = font.metrics();
    let forced_gdi = std::env::var_os(TEXT_BACKEND_ENV).is_some_and(|value| value == "gdi");
    let dwrite = if forced_gdi {
        None
    } else {
        attempt(|| DirectWriteMetrics::with_family(font.dpi(), font.font_size(), family, design))
            .into_primary()
    };
    TabbedMetrics::new(
        kern_view::CachingMetrics::new(FallbackMetrics {
            gdi,
            dwrite,
            forced_gdi,
        }),
        tab_width,
    )
    .with_document_layout()
}

/// One line of the report [`report_backend`] writes.
///
/// The measure and paint paths are both named: they are one decision (the
/// DirectWrite backend is only built when it can paint), so a line that
/// reports `text-backend=directwrite` also reports `paint=directwrite`.
fn backend_line(path: TextPath, dwrite: Option<&DirectWriteMetrics>, forced_gdi: bool) -> String {
    match dwrite {
        Some(dwrite) => format!(
            "text-backend={} paint={} dpi={} font-size={} pixels={} family={} mono={} line-height={} ascent={}",
            path,
            TextPath::DirectWrite,
            dwrite.dpi(),
            dwrite.font_size(),
            dwrite.pixels(),
            dwrite.family(ShapeStyle::REGULAR),
            dwrite.family(ShapeStyle::MONOSPACE),
            dwrite.line_height(),
            dwrite.ascent(),
        ),
        None if forced_gdi => format!(
            "text-backend={} paint={} (DirectWrite disabled by {TEXT_BACKEND_ENV}=gdi)",
            path,
            TextPath::Gdi,
        ),
        None => format!(
            "text-backend={} paint={} (DirectWrite unavailable, using the GDI font)",
            path,
            TextPath::Gdi,
        ),
    }
}

/// Report the active text backend: one line on stderr, and appended to the
/// file named by [`RENDER_LOG_ENV`] when it is set.
///
/// Best effort by design: a diagnostic must never block startup or editing, so
/// an unusable path is ignored after the stderr note.
pub fn report_backend(metrics: &FallbackMetrics) {
    let forced_gdi = std::env::var_os(TEXT_BACKEND_ENV).is_some_and(|value| value == "gdi");
    let line = backend_line(metrics.path(), metrics.dwrite(), forced_gdi);
    eprintln!("kern-shell: {line}");
    let Some(path) = std::env::var_os(RENDER_LOG_ENV) else {
        return;
    };
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(file, "{line}");
    }
}

/// The `IDWriteBitmapRenderTarget` bound to one paint surface size, kept
/// across paints and recreated only when the size changes.
pub struct DwriteTarget {
    family: std::rc::Weak<DwriteText>,
    raster: Option<Rc<RefCell<raster::Cache>>>,
    target: IDWriteBitmapRenderTarget,
    renderers: RefCell<Vec<(Color, IDWriteTextRenderer)>>,
    width: i32,
    height: i32,
}

/// The cached render target for `dc`, created or resized as needed.
fn ensure_target<'a>(
    slot: &'a mut Option<DwriteTarget>,
    text: &DirectWriteMetrics,
    dc: HDC,
    width: i32,
    height: i32,
) -> Option<&'a DwriteTarget> {
    let matches = slot.as_ref().is_some_and(|target| {
        target.width == width
            && target.height == height
            && target.family.as_ptr() == Rc::as_ptr(&text.text)
    });
    if !matches {
        // Whatever was cached is released: a target of the wrong size (or one
        // whose creation is about to fail) must not stay alive.
        *slot = None;
        // SAFETY: `dc` is the painter's live device context; the target owns
        // its own bitmap and is only used while it lives in the slot.
        let target = unsafe {
            text.gdi_interop()
                .CreateBitmapRenderTarget(Some(dc), width.max(1) as u32, height.max(1) as u32)
                .ok()?
        };
        // Font sizes already carry the DPI scale: one DIP is one pixel.
        // SAFETY: plain call on an owned interface.
        unsafe { target.SetPixelsPerDip(1.0).ok()? };
        *slot = Some(DwriteTarget {
            family: Rc::downgrade(&text.text),
            raster: raster::Cache::new(&target, width, height),
            target,
            renderers: RefCell::new(Vec::new()),
            width,
            height,
        });
    }
    slot.as_ref()
}

/// The memory DC belongs to the target. Keep the target alive and at the
/// requested size until the last blit. Never delete or replace its bitmap.
pub(crate) fn frame_dc(
    slot: &mut Option<DwriteTarget>,
    text: &DirectWriteMetrics,
    dc: SysHdc,
    width: i32,
    height: i32,
) -> Option<SysHdc> {
    let target = ensure_target(slot, text, HDC(dc), width, height)?;
    // SAFETY: the target is live in the host throughout the frame.
    let memory = unsafe { target.target.GetMemoryDC() };
    (!memory.0.is_null()).then_some(memory.0)
}

/// One piece of a paint run: text, or a tab whose advance depends on the pen.
enum RunPiece<'a> {
    Text(&'a str),
    Tab,
}

/// Split a run's text at tabs, in order.
///
/// A paint run can merge a tab with its neighbours (the plan merges adjacent
/// segments of one style), but a tab's advance is position-dependent: layout
/// measured it with `tab_advance` from the line origin, not with DirectWrite's
/// default tab stop inside a layout. Drawing the text pieces separately and
/// advancing the pen with the same tab rule keeps glyphs after a tab where the
/// layout measured them.
fn split_tabs(text: &str) -> impl Iterator<Item = RunPiece<'_>> {
    text.split_inclusive('\t').flat_map(|part| {
        let value = part.strip_suffix('\t').unwrap_or(part);
        let text = (!value.is_empty()).then_some(RunPiece::Text(value));
        let tab = (value.len() < part.len()).then_some(RunPiece::Tab);
        text.into_iter().chain(tab)
    })
}

/// One piece of text to draw: what, where and how.
struct PieceDraw<'a> {
    /// The text of the piece.
    piece: &'a str,
    /// Left edge in window pixels.
    x: f32,
    /// Top of the text cell in window pixels.
    cell_top: f32,
    /// The line baseline the layout used.
    line_baseline: f32,
    /// Semantic style: the palette role and the font variant.
    style: Style,
    /// The shaping style the layout measured it with.
    shape: ShapeStyle,
}

/// Draw one text piece at its cell top and the line baseline the layout used.
///
/// Returns the piece's advance (the layout's width including trailing
/// whitespace - the same total the cluster map sums to), or `None` when the
/// layout or the draw failed.
fn draw_piece(
    target: &DwriteTarget,
    text: &DirectWriteMetrics,
    draw: &PieceDraw<'_>,
    palette: &Palette,
) -> Option<f32> {
    if draw.piece.is_empty() {
        return Some(0.0);
    }
    let layout = text.text.layout(draw.piece, draw.shape)?;
    // The layout's own baseline, not the format's: font fallback (CJK, emoji)
    // can give the run a taller first line, and the glyphs must still land on
    // the line's baseline.
    let (baseline, advance, trailing) = layout.paint_geometry()?;
    let x = if draw.shape.rtl {
        draw.x + trailing
    } else {
        draw.x
    };
    let origin_y = crate::paint::baseline_top(draw.cell_top, draw.line_baseline, baseline);
    let color: Color = palette.run_color(draw.style, draw.shape);
    let mut renderers = target.renderers.borrow_mut();
    let renderer = match renderers.iter().position(|(c, _)| *c == color) {
        Some(i) => &renderers[i].1,
        None => {
            if renderers.len() >= 32 {
                renderers.clear();
            }
            let renderer: IDWriteTextRenderer = BitmapRenderer {
                raster: target.raster.clone(),
                target: target.target.clone(),
                rendering_params: text.rendering_params().clone(),
                color: COLORREF(colorref(color)),
                pixels_per_dip: 1.0,
            }
            .into();
            renderers.push((color, renderer));
            &renderers.last()?.1
        }
    };
    // SAFETY: the renderer owns its target and parameters for the call; the
    // layout and renderer are live.
    unsafe { layout.raw.Draw(None, renderer, x, origin_y) }.ok()?;
    Some(advance)
}

/// The painter's DirectWrite text: draws one line's runs through the bitmap
/// render target and leaves everything else (fills, selection, caret, chrome)
/// to the GDI painter around it.
pub struct DwriteTextSink<'a> {
    text: &'a DirectWriteMetrics,
    /// Tab stops of the line's metrics: the same rule the layout measured
    /// tabs with.
    tabs: TabbedMetrics<DirectWriteMetrics>,
    target: &'a mut Option<DwriteTarget>,
    table_target: &'a mut Option<DwriteTarget>,
    pub(crate) failed: bool,
    width: i32,
    height: i32,
}

impl<'a> DwriteTextSink<'a> {
    /// A sink for a `width` x `height` paint surface, reusing `target` and
    /// measuring tabs at `tab_width` columns.
    pub fn new(
        text: &'a DirectWriteMetrics,
        target: &'a mut Option<DwriteTarget>,
        table_target: &'a mut Option<DwriteTarget>,
        width: i32,
        height: i32,
        tab_width: usize,
    ) -> Self {
        Self {
            text,
            tabs: TabbedMetrics::new(text.clone(), tab_width),
            target,
            table_target,
            failed: false,
            width,
            height,
        }
    }
}

impl LineTextSink for DwriteTextSink<'_> {
    fn draw_line(&mut self, dc: SysHdc, line: &LinePaint, palette: &Palette) -> bool {
        let has_labels = line
            .diagrams
            .iter()
            .any(|diagram| !diagram.labels.is_empty());
        if line.runs.is_empty() && line.composition.is_none() && !has_labels {
            // Nothing to shape: no band copy either.
            return true;
        }
        // The line band, clamped to the surface (a partially visible line
        // draws only its visible part).
        let top = line.y.floor().max(0.0) as i32;
        let bottom = (((line.y + line.height).ceil()) as i32).min(self.height);
        if bottom <= top {
            return true;
        }
        // SAFETY: the HDC is the painter's live device context, cast to the
        // same handle type the DirectWrite interop takes.
        let hdc = HDC(dc);
        // IDWriteBitmapRenderTarget draws directly into its bitmap,
        // bypassing the GDI clip. For a table row use a bounded band and
        // blit only the visible pixels. Ordinary text stays on the frame DC.
        let (left, base, width, buffer) = if let Some((a, b)) = line.clip {
            let left = (a.round() as i32).max(0);
            let width = (b.round() as i32).min(self.width) - left;
            if width <= 0 {
                return true;
            }
            let height = (bottom - top).max(1);
            let capacity = self
                .table_target
                .as_ref()
                .filter(|t| t.width == width)
                .map_or(0, |t| t.height)
                .max(height)
                .max(64);
            (
                left,
                top,
                width,
                ensure_target(self.table_target, self.text, hdc, width, capacity),
            )
        } else {
            (
                0,
                0,
                self.width,
                ensure_target(self.target, self.text, hdc, self.width, self.height),
            )
        };
        let Some(target) = buffer else {
            return false;
        };
        // SAFETY: the memory DC belongs to the target and the frame DC is
        // live; both bitmaps are at least the surface size.
        unsafe {
            let memory = target.target.GetMemoryDC();
            let height = bottom - top;
            let direct = memory == hdc;
            if !direct
                && BitBlt(
                    memory,
                    0,
                    top - base,
                    width,
                    height,
                    Some(hdc),
                    left,
                    top,
                    SRCCOPY,
                )
                .is_err()
            {
                return false;
            }
            let mut drawn = true;
            for run in line.runs.iter().chain(line.composition.iter()) {
                let mut x = run.x;
                for piece in split_tabs(&run.text) {
                    match piece {
                        RunPiece::Tab => x += self.tabs.tab_advance(x - line.x),
                        RunPiece::Text(piece) => {
                            let draw = PieceDraw {
                                piece,
                                x: x - left as f32,
                                cell_top: line.y - base as f32,
                                line_baseline: line.baseline,
                                style: run.style,
                                shape: run.shape,
                            };
                            match draw_piece(target, self.text, &draw, palette) {
                                Some(advance) => x += advance,
                                None => {
                                    drawn = false;
                                    break;
                                }
                            }
                        }
                    }
                }
                if !drawn {
                    break;
                }
            }
            // Diagram labels are text lines inside one tall widget line:
            // each carries its own cell top, and the line baseline is the
            // ascent the diagram layout measured with.
            if drawn {
                'labels: for diagram in &line.diagrams {
                    for label in &diagram.labels {
                        let draw = PieceDraw {
                            piece: &label.text,
                            x: label.x - left as f32,
                            cell_top: label.y - base as f32,
                            line_baseline: line.baseline,
                            style: Style::DiagramLabel { edge: label.edge },
                            shape: if label.mono {
                                ShapeStyle::MONOSPACE
                            } else {
                                ShapeStyle::REGULAR
                            },
                        };
                        match draw_piece(target, self.text, &draw, palette) {
                            Some(_) => {}
                            None => {
                                drawn = false;
                                break 'labels;
                            }
                        }
                    }
                }
            }
            if direct {
                // If a layout failed partway through a direct frame the
                // host will repaint the complete surface with the GDI fallback.
                self.failed |= !drawn;
                return drawn;
            }
            // Only copy back a fully drawn band: a partial one is discarded
            // and the GDI painter draws the whole line instead.
            drawn
                && BitBlt(
                    hdc,
                    left,
                    top,
                    width,
                    height,
                    Some(memory),
                    0,
                    top - base,
                    SRCCOPY,
                )
                .is_ok()
        }
    }
}

/// The `IDWriteTextRenderer` that sends glyph runs to the bitmap render
/// target.
#[implement(IDWriteTextRenderer)]
struct BitmapRenderer {
    raster: Option<Rc<RefCell<raster::Cache>>>,
    target: IDWriteBitmapRenderTarget,
    rendering_params: IDWriteRenderingParams,
    color: COLORREF,
    pixels_per_dip: f32,
}

impl windows::Win32::Graphics::DirectWrite::IDWritePixelSnapping_Impl for BitmapRenderer_Impl {
    fn IsPixelSnappingDisabled(
        &self,
        _client_drawing_context: *const core::ffi::c_void,
    ) -> windows::core::Result<BOOL> {
        // Snapping stays enabled (FALSE = not disabled): glyph origins land on
        // whole pixels, the same grid the GDI painter rounds the caret and
        // selection rectangles to. Text is therefore pixel-snapped, not drawn
        // at the layout's exact fractional x.
        Ok(false.into())
    }

    fn GetCurrentTransform(
        &self,
        _client_drawing_context: *const core::ffi::c_void,
        transform: *mut windows::Win32::Graphics::DirectWrite::DWRITE_MATRIX,
    ) -> windows::core::Result<()> {
        // SAFETY: the caller provides a valid out pointer.
        unsafe {
            *transform = windows::Win32::Graphics::DirectWrite::DWRITE_MATRIX {
                m11: 1.0,
                m12: 0.0,
                m21: 0.0,
                m22: 1.0,
                dx: 0.0,
                dy: 0.0,
            };
        }
        Ok(())
    }

    fn GetPixelsPerDip(
        &self,
        _client_drawing_context: *const core::ffi::c_void,
    ) -> windows::core::Result<f32> {
        Ok(self.pixels_per_dip)
    }
}

impl IDWriteTextRenderer_Impl for BitmapRenderer_Impl {
    fn DrawGlyphRun(
        &self,
        _client_drawing_context: *const core::ffi::c_void,
        baseline_origin_x: f32,
        baseline_origin_y: f32,
        measuring_mode: DWRITE_MEASURING_MODE,
        glyph_run: *const DWRITE_GLYPH_RUN,
        _glyph_run_description: *const DWRITE_GLYPH_RUN_DESCRIPTION,
        _client_drawing_effect: windows::core::Ref<'_, windows::core::IUnknown>,
    ) -> windows::core::Result<()> {
        // SAFETY: the caller (DirectWrite) passes a valid glyph run for the
        // duration of the call; the target and parameters are owned by self.
        unsafe {
            let draw = |bounds| {
                self.target.DrawGlyphRun(
                    baseline_origin_x,
                    baseline_origin_y,
                    measuring_mode,
                    glyph_run,
                    &self.rendering_params,
                    self.color,
                    bounds,
                )
            };
            if let Some(mut cache) = self.raster.as_ref().and_then(|r| r.try_borrow_mut().ok()) {
                return cache.draw(
                    &*glyph_run,
                    baseline_origin_x,
                    baseline_origin_y,
                    measuring_mode,
                    self.color,
                    draw,
                );
            }
            draw(None)
        }
    }

    fn DrawUnderline(
        &self,
        _client_drawing_context: *const core::ffi::c_void,
        _baseline_origin_x: f32,
        _baseline_origin_y: f32,
        _underline: *const DWRITE_UNDERLINE,
        _client_drawing_effect: windows::core::Ref<'_, windows::core::IUnknown>,
    ) -> windows::core::Result<()> {
        // No layout this backend draws carries an underline decoration (the
        // paint plan has no underline style); the composition's underline is
        // painted by the GDI pass.
        Ok(())
    }

    fn DrawStrikethrough(
        &self,
        _client_drawing_context: *const core::ffi::c_void,
        _baseline_origin_x: f32,
        _baseline_origin_y: f32,
        _strikethrough: *const DWRITE_STRIKETHROUGH,
        _client_drawing_effect: windows::core::Ref<'_, windows::core::IUnknown>,
    ) -> windows::core::Result<()> {
        // Strikethrough is a paint decoration, not a metrics style: no layout
        // drawn here carries it (the paint plan has no strike decoration), and
        // the strikethrough text color comes from the palette role. Nothing to
        // draw on top of the glyphs.
        Ok(())
    }

    fn DrawInlineObject(
        &self,
        _client_drawing_context: *const core::ffi::c_void,
        _origin_x: f32,
        _origin_y: f32,
        _inline_object: windows::core::Ref<
            '_,
            windows::Win32::Graphics::DirectWrite::IDWriteInlineObject,
        >,
        _is_sideways: BOOL,
        _is_right_to_left: BOOL,
        _client_drawing_effect: windows::core::Ref<'_, windows::core::IUnknown>,
    ) -> windows::core::Result<()> {
        // Widgets are placeholder chars in this renderer, not inline objects.
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::DEFAULT_FONT_SIZE;
    use kern_core::WidgetKind;

    /// Initialize COM on this test thread (each test runs on a fresh thread;
    /// a failure - e.g. an already-initialized apartment - is not fatal).
    pub(super) fn com() {
        // SAFETY: the thread lives for the test and no COM object outlives it.
        let _ = unsafe {
            windows::Win32::System::Com::CoInitializeEx(
                None,
                windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
            )
        };
    }

    fn image() -> WidgetKind {
        WidgetKind::Image {
            destination: "i.png".to_string(),
            title: None,
            alt: "i".to_string(),
        }
    }

    #[test]
    fn rtl_runs_anchor_physical_bounds_including_spaces() {
        use windows::Win32::Graphics::DirectWrite::DWRITE_HIT_TEST_METRICS;
        com();
        let Some(text) = DwriteText::new(96, DEFAULT_FONT_SIZE) else {
            return;
        };
        for s in ["שלום", " שלום ", "العربية", "، ", "(שלום)"] {
            let style = ShapeStyle {
                rtl: true,
                ..ShapeStyle::REGULAR
            };
            let run = text.layout(s, style).unwrap();
            let (_, width, trailing) = run.paint_geometry().unwrap();
            let edge = |i, end| {
                let (mut x, mut y) = (0., 0.);
                let mut hit = DWRITE_HIT_TEST_METRICS::default();
                // SAFETY: the offsets denote a character of this live run.
                unsafe {
                    run.raw
                        .HitTestTextPosition(i, end, &mut x, &mut y, &mut hit)
                }
                .unwrap();
                assert_eq!(hit.bidiLevel % 2, 1);
                x + trailing
            };
            let right = edge(0, false);
            let left = edge(s.encode_utf16().count() as u32 - 1, true);
            assert!(
                left.abs() < 0.1 && (right - width).abs() < 0.1,
                "{s:?} left={left}, right={right}, width={width}"
            );
        }
    }

    #[test]
    fn layouts_are_reused_by_style_and_bounded() {
        com();
        let Some(text) = DwriteText::new(96, DEFAULT_FONT_SIZE) else {
            return;
        };
        let run = text.layout("한글🙂 ", ShapeStyle::REGULAR).unwrap();
        let again = text.layout("한글🙂 ", ShapeStyle::REGULAR).unwrap();
        assert!(Rc::ptr_eq(&run, &again));
        assert_eq!(run.paint_geometry(), again.paint_geometry());
        let mono = text.layout("한글🙂 ", ShapeStyle::MONOSPACE).unwrap();
        assert!(!Rc::ptr_eq(&run, &mono));
        for i in 0..MAX_LAYOUTS + 10 {
            text.layout(&i.to_string(), ShapeStyle::REGULAR).unwrap();
        }
        assert_eq!(text.layouts.borrow().order.len(), MAX_LAYOUTS);
        assert!(text
            .layouts
            .borrow()
            .get(ShapeStyle::REGULAR, "한글🙂 ")
            .is_none());
        for i in 0..100 {
            text.layout(&format!("{i}{}", "x".repeat(2000)), ShapeStyle::REGULAR)
                .unwrap();
        }
        let cache = text.layouts.borrow();
        assert!(cache.bytes <= MAX_LAYOUT_BYTES);
        assert_eq!(
            cache.order.len(),
            cache.entries.values().map(|e| e.len()).sum::<usize>()
        );
        // A paint already holding a layout can finish even after eviction.
        assert!(run.paint_geometry().unwrap().1 > 0.);
    }

    #[test]
    fn the_gdi_backend_line_names_the_path() {
        let line = backend_line(TextPath::Gdi, None, false);
        assert!(line.contains("text-backend=gdi paint=gdi"), "{line}");
        assert!(line.contains("DirectWrite unavailable"), "{line}");
        // Forced off is reported as a choice, not a failure.
        let forced = backend_line(TextPath::Gdi, None, true);
        assert!(
            forced.contains("disabled by KERN_TEXT_BACKEND=gdi"),
            "{forced}"
        );
    }

    #[test]
    fn document_font_changes_advances_without_changing_code_or_dpi() {
        com();
        for dpi in [96, 144, 192] {
            let default = DirectWriteMetrics::new(dpi, 16.).unwrap();
            let serif =
                DirectWriteMetrics::with_family(dpi, 16., "Georgia", FontDesign::System).unwrap();
            assert_eq!(serif.family(ShapeStyle::BOLD), "Georgia");
            assert_eq!(serif.family(ShapeStyle::MONOSPACE), MONOSPACE_FAMILY);
            let math = ShapeStyle::from_set(kern_core::StyleSet::MATH);
            assert_eq!(serif.family(math), PROPORTIONAL_FAMILY);
            let panel = ShapeStyle {
                math_panel: true,
                ..math
            };
            assert_eq!(serif.family(panel), crate::gdi::formula_face());
            assert!(
                serif.shape_styled("π² = ∑ₙ", panel).advance
                    > serif.shape_styled("π² = ∑ₙ", math).advance
            );
            assert_eq!(
                serif.shape_styled("π² = ∑ₙ", math),
                default.shape_styled("π² = ∑ₙ", math)
            );
            assert_ne!(default.fingerprint(), serif.fingerprint());
            let run = "Window settings 한글";
            assert_ne!(default.run_advance(run), serif.run_advance(run));
            let style = ShapeStyle::MONOSPACE;
            assert_eq!(
                default.shape_styled(run, style),
                serif.shape_styled(run, style)
            );
            assert_eq!(default.dpi(), serif.dpi());
        }
    }

    #[test]
    fn directwrite_metrics_shape_real_text() {
        com();
        let metrics =
            DirectWriteMetrics::new(96, DEFAULT_FONT_SIZE).expect("DirectWrite on Windows");
        // A combining mark stays one two-unit cluster with its base.
        let run = metrics.shape_styled("e\u{301}x", ShapeStyle::REGULAR);
        assert!(run.is_valid_for("e\u{301}x"), "{run:?}");
        assert_eq!(run.clusters.len(), 2, "{run:?}");
        assert_eq!(run.clusters[0].range, 0..3, "{run:?}");
        // An astral char is one two-unit cluster between one-unit ones.
        let astral = metrics.shape_styled("a🙂b", ShapeStyle::REGULAR);
        assert_eq!(astral.clusters.len(), 3, "{astral:?}");
        assert_eq!(astral.clusters[1].range, 1..5, "{astral:?}");
        // Real advances and vertical metrics. The space advance is what tab
        // stops are built from, so it must be positive.
        assert!(metrics.advance('W') > 0.0);
        assert!(metrics.advance(' ') > 0.0);
        assert!(metrics.ascent() > 0.0);
        assert!(
            metrics.line_height() > metrics.ascent(),
            "{} {}",
            metrics.line_height(),
            metrics.ascent()
        );
        // The bold and monospace faces are not the regular one.
        assert!(
            metrics.advance_styled('M', ShapeStyle::BOLD)
                > metrics.advance_styled('M', ShapeStyle::REGULAR)
        );
        assert!(
            metrics.advance_styled('i', ShapeStyle::MONOSPACE)
                > metrics.advance_styled('i', ShapeStyle::REGULAR)
        );
    }

    #[test]
    fn fallback_metrics_selects_one_backend() {
        com();
        let Some(font) = GdiFont::new_for_dpi(96, DEFAULT_FONT_SIZE) else {
            panic!("GDI font creation failed");
        };
        let gdi = font.metrics();
        // The injected failure: no DirectWrite backend.
        let forced = FallbackMetrics {
            gdi: gdi.clone(),
            dwrite: None,
            forced_gdi: true,
        };
        assert_eq!(forced.path(), TextPath::Gdi);
        assert!(forced.widget_advance(&image()) > 0.0, "GDI widget width");
        // The force survives a settings change: no silent re-enable.
        let configured = forced
            .with_config(&Config {
                font_size: 20.0,
                ..Config::default()
            })
            .expect("GDI can represent the config");
        assert_eq!(configured.path(), TextPath::Gdi);
        // With DirectWrite available, one backend covers measure and paint.
        let dwrite = DirectWriteMetrics::new(96, DEFAULT_FONT_SIZE).expect("DirectWrite");
        let active = FallbackMetrics {
            gdi,
            dwrite: Some(dwrite),
            forced_gdi: false,
        };
        assert_eq!(active.path(), TextPath::DirectWrite);
        assert!(active.advance(' ') > 0.0);
        assert!(active.widget_advance(&image()) > 0.0);
        let line = backend_line(active.path(), active.dwrite(), false);
        assert!(
            line.contains("text-backend=directwrite paint=directwrite"),
            "{line}"
        );
    }

    /// Split runs at tabs: a tab is never drawn as part of a text piece.
    #[test]
    fn runs_split_at_tabs() {
        let pieces: Vec<RunPiece<'_>> = split_tabs("abc\tdef\t\t").collect();
        assert_eq!(pieces.len(), 5, "abc, tab, def, tab, tab: {}", pieces.len());
        match &pieces[0] {
            RunPiece::Text(text) => assert_eq!(*text, "abc"),
            RunPiece::Tab => panic!("first piece is text"),
        }
        assert!(matches!(pieces[1], RunPiece::Tab));
        assert!(matches!(pieces[2], RunPiece::Text("def")));
        assert!(matches!(pieces[3], RunPiece::Tab));
        assert!(matches!(pieces[4], RunPiece::Tab));
        // Plain text is one piece; the empty run is no piece.
        assert_eq!(split_tabs("abc").count(), 1);
        assert!(split_tabs("").next().is_none());
    }

    /// Record cluster maps for the pure conversion fixtures in
    /// [`crate::dwrite`].
    ///
    /// Ignored because it needs a real Windows text stack; run it on the
    /// Windows host and paste the printed entries into the fixture table:
    ///
    /// ```text
    /// cargo test -p kern-shell --lib record_cluster_maps -- --ignored --nocapture
    /// ```
    #[test]
    #[ignore = "records fixtures on a Windows host"]
    fn record_cluster_maps() {
        // Each test runs on its own thread: COM is per thread.
        com();
        let Some(text) = DwriteText::new(96, DEFAULT_FONT_SIZE) else {
            panic!("DirectWrite is not available on this host");
        };
        for (sample, style) in [
            ("Hello, world", ShapeStyle::REGULAR),
            ("e\u{301}x", ShapeStyle::REGULAR),
            ("a🙂b", ShapeStyle::REGULAR),
            ("fi fl AV", ShapeStyle::MONOSPACE),
        ] {
            let Some(layout) = text.layout(sample, style) else {
                panic!("layout failed for {sample:?}");
            };
            let Some(clusters) = DwriteText::clusters(&layout.raw) else {
                panic!("cluster metrics for {sample:?}");
            };
            let mut text_metrics =
                windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_METRICS::default();
            // SAFETY: the out pointer is valid.
            unsafe { layout.raw.GetMetrics(&mut text_metrics) }.expect("text metrics");
            let mut sum = 0.0f32;
            let entries: Vec<String> = clusters
                .iter()
                .map(|cluster| {
                    sum += cluster.width;
                    format!("({}, {:?})", cluster.length, cluster.width)
                })
                .collect();
            println!(
                "text: {sample:?} family: {:?}\nclusters: &[{}]\ncluster-sum: {sum:?} layout-width: {:?} trailing: {:?}",
                if style.monospace {
                    MONOSPACE_FAMILY
                } else {
                    PROPORTIONAL_FAMILY
                },
                entries.join(", "),
                text_metrics.width,
                text_metrics.widthIncludingTrailingWhitespace
            );
        }
    }
}
