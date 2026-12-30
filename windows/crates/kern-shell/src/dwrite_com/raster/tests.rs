//! Compare every pixel against an independent DirectWrite target.
use super::*;
use windows_sys::Win32::Foundation::RECT as SysRect;
use windows_sys::Win32::Graphics::Gdi::{CreateSolidBrush, DeleteObject, FillRect};

const WIDTH: i32 = 448;
const HEIGHT: i32 = 128;

fn new_target(metrics: &DirectWriteMetrics, cached: bool) -> DwriteTarget {
    let mut handle = None;
    ensure_target(&mut handle, metrics, HDC::default(), WIDTH, HEIGHT).unwrap();
    let mut target = handle.unwrap();
    if !cached {
        target.raster = None;
    }
    target
}

fn frame(
    target: &DwriteTarget,
    metrics: &DirectWriteMetrics,
    draw: &PieceDraw<'_>,
    palette: &Palette,
    highlight: i32,
) -> Vec<u32> {
    let whole = RECT {
        left: 0,
        top: 0,
        right: WIDTH,
        bottom: HEIGHT,
    };
    // SAFETY: this test thread owns both the COM target and its memory DC.
    unsafe {
        let fill = |right: i32, color: Color| {
            let brush = CreateSolidBrush(colorref(color));
            assert!(!brush.is_null());
            let rect = SysRect {
                left: 0,
                top: 0,
                right,
                bottom: HEIGHT,
            };
            let ok = FillRect(target.target.GetMemoryDC().0, &rect, brush);
            DeleteObject(brush);
            assert_ne!(ok, 0);
        };
        fill(WIDTH, palette.background);
        if highlight > 0 {
            fill(highlight, palette.selection);
        }
    }
    draw_piece(target, metrics, draw, palette).unwrap();
    let mut out = Vec::new();
    let mut surface = Surface::new(&target.target, WIDTH, HEIGHT).unwrap();
    assert!(surface.capture(whole, &mut out));
    out
}

#[test]
fn exact_directwrite_pixels_across_scrolls_highlights_and_fallback_fonts() {
    super::super::tests::com();
    for dpi in [96, 144, 192] {
        let Some(text) = DirectWriteMetrics::new(dpi, 16.) else {
            return;
        };
        let cached = new_target(&text, true);
        let reference = new_target(&text, false);
        let cache = cached.raster.as_ref().expect("32-bit bitmap render target");
        for (s, shape) in [
            ("Heading with AV fi", ShapeStyle::REGULAR),
            ("한글👩‍💻 cafe\u{301}", ShapeStyle::REGULAR),
            (
                "שלום العربية",
                ShapeStyle {
                    rtl: true,
                    ..ShapeStyle::REGULAR
                },
            ),
            ("let a = x + 1;", ShapeStyle::MONOSPACE),
            ("\u{301}\u{301}A ffi…", ShapeStyle::REGULAR),
        ] {
            for (x, highlight, palette) in [
                (8., 0, Palette::LIGHT),
                (8., 59, Palette::LIGHT),
                (8., 60, Palette::LIGHT),
                (8., 60, Palette::DARK),
                (8.25, 59, Palette::DARK),
                (8.75, 59, Palette::DARK),
                (-9.5, 59, Palette::DARK),
                (400., WIDTH, Palette::HIGH_CONTRAST),
            ] {
                for base in [
                    42., 75., 35., 58., -4., 127., 96.25, 86.25, 62.5, 61.75, 60., 57.,
                ] {
                    let draw = PieceDraw {
                        piece: s,
                        x,
                        cell_top: base - text.text.ascent,
                        line_baseline: text.text.ascent,
                        style: Style::PLAIN,
                        shape,
                    };
                    let a = frame(&cached, &text, &draw, &palette, highlight);
                    let b = frame(&reference, &text, &draw, &palette, highlight);
                    if let Some(i) = a.iter().zip(&b).position(|(v, w)| v != w) {
                        panic!("dpi={dpi} x={x} y={base} highlight={highlight} {s:?} at ({},{}) {:08x}/{:08x}",i%WIDTH as usize,i/WIDTH as usize,a[i],b[i]);
                    }
                }
            }
        }
        let cache = cache.borrow();
        assert!(
            cache.hits > 50,
            "Cache unused at {dpi} DPI ({} hits)",
            cache.hits
        );
        assert!(cache.pixels <= PIXEL_BUDGET);
    }
}

#[test]
fn changing_runs_stay_within_the_pixel_budget_and_do_not_alias() {
    super::super::tests::com();
    let Some(text) = DirectWriteMetrics::new(96, 16.) else {
        return;
    };
    let cached = new_target(&text, true);
    let reference = new_target(&text, false);
    let cache = cached.raster.as_ref().unwrap();
    for n in 0..SLOTS * 2 {
        let s = format!("Common prefix {n:04} and suffix");
        let draw = PieceDraw {
            piece: &s,
            x: 3.,
            cell_top: 12.,
            line_baseline: text.text.ascent,
            style: Style::PLAIN,
            shape: ShapeStyle::REGULAR,
        };
        let expected = frame(&reference, &text, &draw, &Palette::LIGHT, 43);
        for _ in 0..3 {
            assert!(
                frame(&cached, &text, &draw, &Palette::LIGHT, 43) == expected,
                "text changed at {n}"
            );
        }
        let cache = cache.borrow();
        let actual: usize = cache
            .entries
            .iter()
            .flatten()
            .map(|e| e.patch.capacity())
            .sum();
        assert_eq!(cache.pixels, actual);
        assert!(actual <= PIXEL_BUDGET);
    }
    assert!(cache.borrow().hits >= SLOTS * 2);
}

#[test]
fn cached_document_matches_a_clean_paint_after_each_fractional_scroll() {
    use crate::{
        app::Event,
        gdi::{GdiBrushes, GdiPainter},
        paint::Painter,
        App,
    };
    use kern_view::Caret;
    super::super::tests::com();
    let input=concat!(
        "# A heading with **bold**\n\n",
        "Mixed 👩🏽‍🚀, cafe\u{301}, 한글 and x\u{323}\u{323}\u{308}\u{308}y in a paragraph with `code`, [link](file.md), ~~strike~~ and *emphasis*.\n\n",
        "שלום, עולם\n\n",
        "> A quote with **mixed** text\n\n",
        "- [ ] Task\n- [x] Done\n\n",
        "~~~rust\nfn main() {\n    let example = 42; // comment\n}\n~~~\n\n",
        "| Left | Right |\n|---|---:|\n|text|Another label|\n\n",
    ).repeat(5);
    for dpi in [96, 144, 192] {
        let font = GdiFont::new_for_dpi(dpi, 16.).unwrap();
        let metrics = platform_metrics(&font, 4);
        let Some(text) = metrics.base().inner().dwrite().cloned() else {
            return;
        };
        let mut app = App::from_text(metrics, &input, 680., 497.);
        app.handle(Event::Focus(true));
        let brushes = GdiBrushes::new(&app.paint_plan().palette).unwrap();
        let mut hot = None;
        let mut cold = None;
        let mut hot_table = None;
        let mut cold_table = None;
        for step in 0..104 {
            match step {
                3 => app.state_mut().set_selection_ends(
                    Caret::before(2),
                    Caret::before(input.find("Done").unwrap()),
                ),
                9 => app
                    .state_mut()
                    .set_caret(Caret::before(input.find("Done").unwrap())),
                25 => {
                    app.handle(Event::FindOpen);
                    app.handle(Event::FindQueryChanged("text".into()));
                }
                43 => {
                    app.handle(Event::FindClose);
                }
                _ => {}
            }
            let delta = if step < 52 { 1.0 } else { -1.0 }
                * [0.5, 1.25, 6., 3.0 * text.line_height(), 23.75, 0.][step % 6];
            app.handle(Event::Wheel(delta));
            let plan = app.paint_plan();
            let (w, h) = plan.pixel_size();
            let paint = |target: &mut Option<DwriteTarget>,
                         table: &mut Option<DwriteTarget>,
                         cached: bool| {
                if !cached {
                    *target = None;
                    *table = None;
                }
                ensure_target(target, &text, HDC::default(), w, h).unwrap();
                if !cached {
                    target.as_mut().unwrap().raster = None;
                }
                // SAFETY: the target remains live for the whole paint.
                let dc = unsafe { target.as_ref().unwrap().target.GetMemoryDC() }.0;
                let mut sink = DwriteTextSink::new(&text, target, table, w, h, 4);
                GdiPainter::new(dc, &font, &brushes)
                    .with_text_sink(&mut sink)
                    .paint(&plan);
                assert!(!sink.failed);
                let mut surface = Surface::new(&target.as_ref().unwrap().target, w, h).unwrap();
                let mut result = Vec::with_capacity((w * h) as usize);
                for top in (0..h).step_by(64) {
                    assert!(surface.capture(
                        RECT {
                            left: 0,
                            top,
                            right: w,
                            bottom: h.min(top + 64)
                        },
                        &mut result
                    ));
                }
                result
            };
            let a = paint(&mut hot, &mut hot_table, true);
            let b = paint(&mut cold, &mut cold_table, false);
            if let Some(i) = a.iter().zip(&b).position(|(v, w)| (v ^ w) & 0xffffff != 0) {
                panic!(
                    "dpi={dpi} scroll={step} ({},{}) {:08x}/{:08x}",
                    i % w as usize,
                    i / w as usize,
                    a[i],
                    b[i]
                );
            }
        }
        assert!(hot.unwrap().raster.unwrap().borrow().hits > 0);
    }
}

#[test]
fn repeated_rows_store_one_background_and_a_late_mismatch_writes_nothing() {
    let mut pixels = [0x00ffaa11u32; 64];
    let mut region = Region {
        lines: &mut pixels,
        stride: 8,
        range: 1..7,
        area: 6 * 8,
    };
    for row in region.lines.chunks_exact_mut(8) {
        row[1..3].fill(0xff00);
    }
    let mut patch = Vec::new();
    region.record_background(&mut patch);
    assert_eq!(patch.len(), 6);
    patch.resize(6 + region.area, 0xaabbcc);
    region.lines[62] = 0x112233;
    let before = region.lines.to_vec();
    assert!(!region.reuse(&patch));
    assert_eq!(&*region.lines, &before);
    region.record_background(&mut patch);
    assert_eq!(patch.len(), region.area);
    patch.resize(2 * region.area, 0xaabbcc);
    assert!(region.reuse(&patch));
    for row in region.lines.chunks_exact(8) {
        assert_eq!(row[0], 0xffaa11);
        assert_eq!(&row[1..7], &[0xaabbcc; 6]);
        assert_eq!(row[7], 0xffaa11);
    }
}

#[test]
fn moving_in_from_a_clipped_edge_leaves_complete_letters() {
    super::super::tests::com();
    let Some(text) = DirectWriteMetrics::new(96, 18.) else {
        return;
    };
    for (x, edge) in [(6.5, 5.), (14.25, 128.), (-3., 2.), (363., 130.)] {
        let cached = new_target(&text, true);
        let reference = new_target(&text, false);
        for base in [edge, edge, edge, 46., 82., 90., 75., edge, 34.] {
            let draw = PieceDraw {
                piece: "Kern 한글 gyp",
                x,
                cell_top: base - text.ascent(),
                line_baseline: text.ascent(),
                style: Style::PLAIN,
                shape: ShapeStyle::REGULAR,
            };
            let a = frame(&cached, &text, &draw, &Palette::LIGHT, 0);
            let b = frame(&reference, &text, &draw, &Palette::LIGHT, 0);
            assert!(a == b, "origin {x} {base}, started at {edge}");
        }
    }
}
