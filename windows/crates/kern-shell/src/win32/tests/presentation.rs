//! The desktop compositor is outside these tests. Use native update regions
//! and private bitmap destinations to check every pixel supplied to Windows.
use super::*;

/// Exercise the same private DC the native paint loop uses. Compare a
/// partial update with a forced full repaint, including anti-aliased edges.
#[test]
fn retained_frame_equals_fresh_pixels_after_typing_and_undo() {
    use windows_sys::Win32::Graphics::Gdi::{
        CreateDIBSection, CreateRectRgn, GdiFlush, GetDC, GetUpdateRgn, ReleaseDC, RestoreDC,
        SaveDC, SelectClipRgn, ValidateRect, BITMAPINFO, BI_RGB, DIB_RGB_COLORS,
    };
    let window = Window::new("KernRetainedFrame");
    window.show_offscreen();
    let hwnd = window.0;
    // SAFETY: the test owns the window, DC and bitmap on the same thread.
    // Read each bitmap only after flushing GDI and before deselection.
    unsafe {
        let screen = GetDC(hwnd);
        let mut r = RECT::default();
        assert_ne!(GetClientRect(hwnd, &mut r), 0);
        let mut spec = BITMAPINFO::default();
        spec.bmiHeader.biSize = std::mem::size_of_val(&spec.bmiHeader) as u32;
        spec.bmiHeader.biWidth = r.right;
        spec.bmiHeader.biHeight = -r.bottom;
        spec.bmiHeader.biPlanes = 1;
        spec.bmiHeader.biBitCount = 32;
        spec.bmiHeader.biCompression = BI_RGB;
        let mut pixels = ptr::null_mut();
        let bitmap = CreateDIBSection(
            screen,
            &spec,
            DIB_RGB_COLORS,
            &mut pixels,
            ptr::null_mut(),
            0,
        );
        assert!(!bitmap.is_null());
        let out = CreateCompatibleDC(screen);
        let stock = SelectObject(out, bitmap);
        ReleaseDC(hwnd, screen);
        let capture = |host: &mut Host| {
            // Preserve the destination between paints and apply exactly
            // the region that BeginPaint would expose. Avoid an unrelated
            // system invalidation masking a missed changed row.
            let frame = present::Frame::prepare(hwnd, host);
            assert_ne!(ValidateRect(hwnd, ptr::null()), 0);
            frame.invalidate(hwnd);
            let region = CreateRectRgn(0, 0, 0, 0);
            assert!(!region.is_null());
            assert_ne!(GetUpdateRgn(hwnd, region, 0), 0);
            let saved = SaveDC(out);
            assert_ne!(saved, 0);
            assert_ne!(SelectClipRgn(out, region), 0);
            render_frame(out, host, frame);
            assert_ne!(RestoreDC(out, saved), 0);
            DeleteObject(region);
            GdiFlush();
            std::slice::from_raw_parts(pixels as *const u32, (r.right * r.bottom) as usize)
                .iter()
                .map(|p| p & 0xffffff)
                .collect::<Vec<_>>()
        };
        let compare = |a: &[u32], b: &[u32], operation: &str| {
            let mut changes = Vec::new();
            for (row, (x, y)) in a
                .chunks_exact(r.right as usize)
                .zip(b.chunks_exact(r.right as usize))
                .enumerate()
            {
                let count = x.iter().zip(y).filter(|(p, q)| p != q).count();
                if count != 0 {
                    changes.push((
                        row,
                        count,
                        x.iter()
                            .zip(y)
                            .enumerate()
                            .filter(|(_, (a, b))| a != b)
                            .take(4)
                            .map(|(i, (a, b))| format!("{i} {a:06x}/{b:06x}"))
                            .collect::<Vec<_>>(),
                    ));
                }
            }
            assert!(
                changes.is_empty(),
                "{operation}, pixel differences by scan line: {changes:?}"
            );
        };
        with_host(hwnd, |host| {
            let sample = concat!(
                "# Notes\n\nKern **bold** and `inline`.\n\n",
                "- [x] Read\n- [ ] Edit\n\n> Callout\n\n```rust\nlet x = true;\n```"
            );
            host.app.handle(Event::Text(sample.into()));
            host.app.state_mut().set_caret(kern_view::Caret::before(11));
            let original = capture(host);
            assert!(original.windows(2).any(|pair| pair[0] != pair[1]));
            host.app.handle(Event::Text("한".into()));
            let partial = capture(host);
            assert_ne!(
                original
                    .iter()
                    .zip(&partial)
                    .filter(|(a, b)| a != b)
                    .count(),
                0
            );
            host.buffer.frame = None;
            let full = capture(host);
            compare(&partial, &full, "partial frame diverged");
            host.app.handle(Event::Key(
                KeyEvent::new(Key::Char('z')).with(Modifiers::CTRL),
            ));
            let restored = capture(host);
            compare(&restored, &original, "undo left stale pixels");
        })
        .unwrap();
        // A new query can leave every editor line untouched (two
        // consecutive misses) or change only highlights and the caret.
        for event in [
            Event::FindOpen,
            Event::FindQueryChanged("Kern".into()),
            Event::FindQueryChanged("xxxx".into()),
            Event::FindQueryChanged("xxxy".into()),
            Event::FindQueryChanged("a".into()),
            Event::FindNext,
            Event::FindToggleReplace,
            Event::FindReplaceChanged("edit".into()),
            Event::FindReplaceOne,
            Event::FindClose,
        ] {
            dispatch(hwnd, event);
            with_host(hwnd, |host| {
                let retained = capture(host);
                host.buffer.frame = None;
                compare(&retained, &capture(host), "stale Find pixels");
            })
            .unwrap();
        }
        // Check overhangs, wrapped table cells and a partially visible row
        // against an independently cleared destination after every change.
        with_host(hwnd, |host| {
            host.app.handle(Event::Focus(true));
            let test_path = crate::test_dirs::scratch_dir("canvas").join("canvas.md");
            for (text, needle, input) in [
                ("# 한글\n\nA café and 👩🏽‍🚀 below\n\nÁrbol", "and", "Å"),
                ("before\n\n- [x] café\n- [ ] next\n\nafter", "next", "🎉"),
                ("one\n\n> quoted **label**\n> text\n\nthree", "label", "א"),
                (
                    "# Gaps\n\n~~~rs\nlet first=1;\nlet next=2;\n~~~\n\nAfter",
                    "next",
                    "ü",
                ),
                (
                    "| header | label |\n|---|---|\n| one | two |\n| three | four |",
                    "two",
                    "字",
                ),
                ("one\n\nالعربية مثال\n\nfour", "مثال", "م"),
                (
                    "# Document\n\nx\u{0323}\u{0323}\u{0308}\u{0308}y\n\n### Row",
                    "y",
                    "分",
                ),
            ] {
                let at = text.find(needle).unwrap();
                host.app.open_text(test_path.clone(), text);
                host.app.state_mut().set_caret(kern_view::Caret::before(at));
                host.buffer.frame = None;
                let before = capture(host);
                host.app.handle(Event::Text(input.into()));
                let partial = capture(host);
                host.buffer.frame = None;
                compare(
                    &partial,
                    &capture(host),
                    &format!("insert {input} in {text}"),
                );
                host.app.handle(Event::Key(
                    KeyEvent::new(Key::Char('z')).with(Modifiers::CTRL),
                ));
                compare(&before, &capture(host), &format!("undo {input} in {text}"));
                host.app.state_mut().select_word(at);
                let selected = capture(host);
                host.buffer.frame = None;
                compare(&selected, &capture(host), &format!("select in {text}"));
            }
            host.app
                .open_text(test_path, &"# Kern\n\nA line with **bold**\n\n".repeat(40));
            for pixels in [0.0, 25.25, 89.75, 366.5, -150., -400.] {
                host.app.handle(Event::Wheel(pixels));
                let scrolled = capture(host);
                host.buffer.frame = None;
                compare(&scrolled, &capture(host), "partially visible row");
            }
        })
        .unwrap();
        dispatch(hwnd, Event::OutlineRequested);
        dispatch(hwnd, Event::OverlayQueryChanged("K".into()));
        let before = with_host(hwnd, capture).unwrap();
        SendMessageW(hwnd, WM_IME_STARTCOMPOSITION, 0, 0);
        deliver_composition(hwnd, None, Some("한".into()));
        with_host(hwnd, |host| {
            let cell = composition_cell(host).unwrap();
            let frame = capture(host);
            let changed = (cell.y as i32..cell.bottom() as i32).any(|y| {
                let row = y as usize * r.right as usize;
                (cell.x as usize..cell.right() as usize).all(|x| frame[row + x] != before[row + x])
            });
            assert!(changed, "no underline at candidate exclusion {cell:?}");
            host.buffer.frame = None;
            compare(&frame, &capture(host), "stale composition pixels");
        })
        .unwrap();
        SendMessageW(hwnd, WM_IME_ENDCOMPOSITION, 0, 0);
        with_host(hwnd, |host| {
            compare(
                &before,
                &capture(host),
                "cancelled input left marks in the picker",
            );
        })
        .unwrap();
        SelectObject(out, stock);
        DeleteObject(bitmap);
        DeleteDC(out);
    }
}

#[test]
fn internal_paints_flush_edits_and_preserve_external_damage() {
    use windows_sys::Win32::Graphics::Gdi::{
        CreateRectRgn, GetUpdateRect, GetUpdateRgn, PtInRegion, RedrawWindow, RDW_ALLCHILDREN,
        RDW_UPDATENOW,
    };
    let window = Window::new("KernInternalPaint");
    window.show_offscreen();
    let hwnd = window.0;
    // SAFETY: a private window placed off the desktop, never activated.
    // No keyboard, screen pixels or clipboard data leave this window.
    unsafe {
        let flush = || {
            assert_ne!(
                RedrawWindow(
                    hwnd,
                    ptr::null(),
                    ptr::null_mut(),
                    RDW_UPDATENOW | RDW_ALLCHILDREN
                ),
                0
            );
            assert_eq!(GetUpdateRect(hwnd, ptr::null_mut(), 0), 0);
        };
        let visible = || {
            with_host(hwnd, |h| {
                let frame = &h.buffer.frame.as_ref().unwrap().1;
                frame
                    .lines
                    .iter()
                    .flat_map(|l| &l.runs)
                    .map(|r| r.text.as_str())
                    .collect::<String>()
            })
            .unwrap()
        };
        dispatch(hwnd, Event::Text("one\n\ntwo".into()));
        flush();
        assert!(visible().contains("two"));
        for _ in 0..3 {
            let before = visible();
            SendMessageW(hwnd, WM_CHAR, b'x' as usize, 0);
            // A queued internal paint has no OS region yet. Flushing it
            // must finish both layout and presentation for this key.
            assert_eq!(GetUpdateRect(hwnd, ptr::null_mut(), 0), 0);
            flush();
            assert_eq!(visible(), before + "x");
        }
        SendMessageW(hwnd, WM_CHAR, b'y' as usize, 0);
        let frame = with_host(hwnd, |h| present::Frame::prepare(hwnd, h)).unwrap();
        let Redraw::Band(top, bottom) = frame.redraw else {
            panic!("expected partial paint")
        };
        let extra = RECT {
            left: 7,
            right: 100,
            top: 185,
            bottom: 199,
        };
        InvalidateRect(hwnd, &extra, 0);
        frame.invalidate(hwnd);
        let rgn = CreateRectRgn(0, 0, 0, 0);
        assert!(!rgn.is_null());
        assert_ne!(GetUpdateRgn(hwnd, rgn, 0), 0);
        let changed = PtInRegion(rgn, 8, (top + bottom) / 2);
        let external = PtInRegion(rgn, 12, 192);
        let untouched = PtInRegion(rgn, 12, 250);
        let lower = frame
            .plan
            .status
            .as_ref()
            .map(|s| PtInRegion(rgn, 12, s.rect.y as i32 + 3));
        DeleteObject(rgn);
        assert_ne!(changed, 0);
        assert_ne!(external, 0);
        assert_eq!(untouched, 0);
        assert_ne!(lower, Some(0));
        flush();
        assert!(visible().ends_with("xxxy"));
        InvalidateRect(hwnd, &extra, 0);
        flush();
        assert!(visible().ends_with("xxxy"));
    }
}

#[test]
fn internal_paints_flush_from_parent_frame_after_each_key() {
    use windows_sys::Win32::Graphics::Gdi::{RedrawWindow, RDW_ALLCHILDREN, RDW_UPDATENOW};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindow, GW_CHILD, WM_NULL, WS_CHILD, WS_CLIPSIBLINGS, WS_VISIBLE,
    };

    // Mirror the frame's direct message forwarding without registering a
    // desktop session, opening files or capturing real input.
    unsafe extern "system" fn parent_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        if msg == WM_CHAR {
            SendMessageW(GetWindow(hwnd, GW_CHILD), msg, wp, lp)
        } else {
            DefWindowProcW(hwnd, msg, wp, lp)
        }
    }
    let root = Window::create(
        "KernPaintParent",
        ptr::null_mut(),
        WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
        Some(parent_proc),
    );
    let editor = Window::create(
        "KernPaintChild",
        root.0,
        WS_CHILD | WS_CLIPSIBLINGS | WS_CLIPCHILDREN | WS_VSCROLL | WS_VISIBLE,
        Some(test_proc),
    );
    root.show_offscreen();
    // SAFETY: both windows belong to this thread. The parent has no
    // user data and is destroyed after its child.
    unsafe {
        assert_eq!(GetWindowLongPtrW(root.0, GWLP_USERDATA), 0);
        assert_eq!(frame::owner(editor.0), root.0);
        let path = crate::test_dirs::scratch_dir("paint").join("host.csv");
        let log = crate::LatencyLog::open(&path).unwrap();
        with_host(editor.0, |h| h.app.set_latency_log(Some(log))).unwrap();
        let mut expected = String::new();
        for key in "Kern examples".chars() {
            expected.push(key);
            // Same trip through the parent as measure-windows.cs.
            SendMessageW(root.0, WM_CHAR, key as usize, 0);
            assert_ne!(
                RedrawWindow(
                    root.0,
                    ptr::null(),
                    ptr::null_mut(),
                    RDW_UPDATENOW | RDW_ALLCHILDREN
                ),
                0
            );
            SendMessageW(root.0, WM_NULL, 0, 0);
            let shown = with_host(editor.0, |h| {
                h.buffer
                    .frame
                    .as_ref()
                    .unwrap()
                    .1
                    .lines
                    .iter()
                    .flat_map(|l| &l.runs)
                    .map(|r| r.text.as_str())
                    .collect::<String>()
            })
            .unwrap();
            assert_eq!(shown, expected);
        }
        with_host(editor.0, |h| h.app.set_latency_log(None)).unwrap();
        let log = std::fs::read_to_string(&path).unwrap();
        for phase in ["raster", "present"] {
            assert!(
                log.matches(&format!(",paint,{phase},")).count() >= expected.len(),
                "{log}"
            );
        }
        assert!(!log.contains("examples"));
    }
}

#[test]
fn internal_paints_keep_the_scroll_position_precise_and_the_native_thumb_current() {
    use windows_sys::Win32::Graphics::Gdi::{RedrawWindow, RDW_ALLCHILDREN, RDW_UPDATENOW};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetScrollBarInfo, OBJID_VSCROLL, SCROLLBARINFO, WM_NCPAINT,
    };
    thread_local! { static COUNT:std::cell::Cell<u32>=const{ std::cell::Cell::new(0) }; }
    unsafe extern "system" fn count_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        if msg == WM_NCPAINT {
            COUNT.with(|n| n.set(n.get() + 1));
        }
        test_proc(hwnd, msg, wp, lp)
    }
    let window = Window::create(
        "KernScrollPaint",
        ptr::null_mut(),
        WS_OVERLAPPEDWINDOW | WS_VSCROLL,
        Some(count_proc),
    );
    window.show_offscreen();
    let hwnd = window.0;
    // SAFETY: a private off-screen window on this thread. Both structures
    // are live for the calls. Never query another application's scroll bar.
    unsafe {
        let flush = || {
            assert_ne!(
                RedrawWindow(
                    hwnd,
                    ptr::null(),
                    ptr::null_mut(),
                    RDW_UPDATENOW | RDW_ALLCHILDREN
                ),
                0
            );
            COUNT.with(|n| n.replace(0))
        };
        let update = |max: i32, page: i32, position: i32| {
            apply_scroll_info(
                hwnd,
                ScrollMetrics {
                    max: max as f32,
                    page: page as f32,
                    position: position as f32,
                },
            );
            let mut actual = SCROLLINFO {
                cbSize: std::mem::size_of::<SCROLLINFO>() as u32,
                fMask: SIF_POS | SIF_RANGE | SIF_PAGE,
                ..Default::default()
            };
            // The logical position has to be exact before any paint flush.
            assert_ne!(GetScrollInfo(hwnd, SB_VERT, &mut actual), 0);
            assert_eq!(
                (actual.nMin, actual.nMax, actual.nPage, actual.nPos),
                (0, max - 1, page as u32, position)
            );
            let mut bar = SCROLLBARINFO {
                cbSize: std::mem::size_of::<SCROLLBARINFO>() as u32,
                ..Default::default()
            };
            assert_ne!(GetScrollBarInfo(hwnd, OBJID_VSCROLL, &mut bar), 0);
            ((bar.xyThumbTop, bar.xyThumbBottom), flush())
        };
        flush();
        let (start, _) = update(10_000_000, 600, 0);
        let (middle, frames) = update(10_000_000, 600, 5_000_000);
        assert!(
            middle.0 > start.0 && frames > 0,
            "missing scrollbar repaint {start:?} {middle:?} {frames}"
        );
        for pos in 5_000_001..=5_000_010 {
            assert_eq!(update(10_000_000, 600, pos), (middle, 0));
        }
        let (end, frames) = update(10_000_000, 600, 9_999_400);
        assert!(end.0 > middle.0 && frames > 0);
        let (short, frames) = update(1200, 600, 600);
        assert!(short.1 - short.0 > end.1 - end.0 && frames > 0);
        assert!(update(600, 600, 0).1 > 0);
        assert!(update(6000, 600, 0).1 > 0);
    }
}
