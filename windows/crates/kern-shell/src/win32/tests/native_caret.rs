//! Check the actual Windows caret on this test thread. There are no global
//! input events or changes to cursor, focus or blink settings.
use super::*;
use windows_sys::Win32::{
    System::Threading::GetCurrentThreadId,
    UI::{
        Input::KeyboardAndMouse::GetFocus,
        WindowsAndMessaging::{
            GetDlgItem, GetGUIThreadInfo, SystemParametersInfoW, GUITHREADINFO, SPI_GETCARETWIDTH,
        },
    },
};

unsafe fn current() -> GUITHREADINFO {
    let mut info = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    assert_ne!(GetGUIThreadInfo(GetCurrentThreadId(), &mut info), 0);
    info
}

unsafe fn check_window(hwnd: HWND) -> RECT {
    SendMessageW(hwnd, WM_PAINT, 0, 0);
    let info = current();
    assert_eq!(info.hwndFocus, hwnd);
    assert_eq!(info.hwndCaret, hwnd);
    let r = info.rcCaret;
    assert!(r.top >= 0 && r.left >= 0 && r.bottom > r.top && r.right > r.left);
    let mut width = 0u32;
    assert_ne!(
        SystemParametersInfoW(SPI_GETCARETWIDTH, 0, ptr::from_mut(&mut width).cast(), 0),
        0
    );
    assert_eq!(r.right - r.left, width.max(1) as i32);
    with_host(hwnd, |h| {
        let mut retained = h
            .buffer
            .frame
            .as_ref()
            .unwrap()
            .1
            .lines
            .iter()
            .filter_map(|l| {
                assert_eq!(l.caret_visible, l.caret.is_some());
                l.caret
            });
        if let Some(cell) = retained.next() {
            assert_eq!(
                (
                    cell.x as i32,
                    cell.y as i32,
                    cell.width as i32,
                    cell.height as i32
                ),
                (r.left, r.top, r.right - r.left, r.bottom - r.top)
            );
            assert!(retained.next().is_none(), "extra insertion mark");
            assert!(!h.app.modal_open(), "caret behind a picker");
        }
    })
    .unwrap();
    r
}

#[test]
fn native_caret_uses_system_width_tracks_layout_and_yields_to_find() {
    let editor = Window::new("KernCaretDocument");
    let hwnd = editor.0;
    // SAFETY: all controls are private to this thread. No real keystrokes.
    unsafe {
        SetFocus(hwnd);
        assert_eq!(GetFocus(), hwnd);
        let start = check_window(hwnd);
        for ch in "Kern 한글".chars() {
            SendMessageW(hwnd, WM_CHAR, ch as usize, 0);
            let at = check_window(hwnd);
            let rect = with_host(hwnd, |h| h.app.paint_plan().caret().unwrap()).unwrap();
            assert_eq!(
                (at.left, at.top, at.bottom),
                (
                    rect.x.round() as i32,
                    rect.y.round() as i32,
                    rect.bottom().round() as i32
                )
            );
        }
        let end = check_window(hwnd);
        assert!(end.left > start.left);
        let left = |hwnd| check_window(hwnd).left;
        SendMessageW(hwnd, WM_KEYDOWN, VK_LEFT.into(), 0);
        assert!(left(hwnd) < end.left);
        for dpi in [144, 192, 96] {
            change_dpi(hwnd, dpi);
            let rect = check_window(hwnd);
            let h = with_host(hwnd, |h| h.app.paint_plan().caret().unwrap().height).unwrap();
            assert!(((rect.bottom - rect.top) as f32 - h).abs() <= 1.);
        }
        dispatch(hwnd, Event::FindOpen);
        let query = GetDlgItem(hwnd, find::QUERY);
        assert!(!query.is_null());
        SetFocus(query);
        assert_eq!(GetFocus(), query);
        assert_eq!(current().hwndCaret, query);
        // A late document paint must not erase the native field caret.
        SendMessageW(hwnd, WM_PAINT, 0, 0);
        assert_eq!(current().hwndCaret, query);
        SendMessageW(query, WM_KEYDOWN, VK_ESCAPE.into(), 0);
        assert!(GetDlgItem(hwnd, find::QUERY).is_null());
        check_window(hwnd);
        SetFocus(ptr::null_mut());
        assert_ne!(current().hwndCaret, hwnd);
        SendMessageW(hwnd, WM_PAINT, 0, 0);
        assert_ne!(current().hwndCaret, hwnd);
    }
}

#[test]
fn native_caret_in_a_picker_tracks_the_ui_font_and_ime_independently() {
    let editor = Window::new("KernCaretPicker");
    let hwnd = editor.0;
    // SAFETY: private editor, no desktop IME injection or clipboard.
    unsafe {
        SetFocus(hwnd);
        with_host(hwnd, |h| {
            h.app.enable_desktop();
            h.app
                .open_text(std::env::current_exe().unwrap(), "# Head\n\nBody");
        })
        .unwrap();
        let document = check_window(hwnd);
        for page in ["commands", "headings", "recent"] {
            if page == "headings" {
                dispatch(hwnd, Event::OutlineRequested);
            } else {
                dispatch(hwnd, Event::CommandPaletteRequested);
                if page == "recent" {
                    dispatch(hwnd, Event::OverlayQueryChanged("Open recent file".into()));
                    dispatch(hwnd, Event::OverlayAccept);
                }
            }
            let prompt = check_window(hwnd);
            assert_ne!((prompt.left, prompt.top), (document.left, document.top));
            dispatch(hwnd, Event::OverlayQueryChanged("한".into()));
            let next = check_window(hwnd);
            assert!(next.left > prompt.left);
            // Filtering changes the row count and recenters the panel.
            let query_top = with_host(hwnd, |h| {
                h.app.paint_plan().overlay.unwrap().query_y.round() as i32
            })
            .unwrap();
            assert_eq!(next.top, query_top);
            SendMessageW(hwnd, WM_IME_STARTCOMPOSITION, 0, 0);
            deliver_composition(hwnd, None, Some("글".into()));
            let composing = check_window(hwnd);
            let cell = with_host(hwnd, |h| composition_cell(h).unwrap()).unwrap();
            assert_eq!(
                (composing.left, composing.top),
                (cell.right().round() as i32, cell.y.round() as i32)
            );
            SendMessageW(hwnd, WM_IME_ENDCOMPOSITION, 0, 0);
            assert_eq!(check_window(hwnd).left, next.left);
            dispatch(hwnd, Event::OverlayCancel);
            let restored = check_window(hwnd);
            assert_eq!((restored.left, restored.top), (document.left, document.top));
            assert_eq!(with_host(hwnd, |h| h.app.text()).unwrap(), "# Head\n\nBody");
        }
    }
}

#[test]
fn native_caret_burst_and_return_to_blink_match_the_underlying_pixels() {
    use crate::gdi::colorref;
    use windows_sys::Win32::Graphics::Gdi::GetPixel;
    let editor = Window::new("KernCaretBurst");
    let hwnd = editor.0;
    // SAFETY: the sampled DC is a private copy of the editor bitmap.
    unsafe {
        SetFocus(hwnd);
        check_window(hwnd);
        SendMessageW(hwnd, WM_CHAR, b'z' as usize, 0);
        SendMessageW(hwnd, WM_CHAR, b' ' as usize, 0);
        let at = check_window(hwnd);
        let sample = |steady| {
            draw(hwnd, |dc, host| {
                let plan = &host.buffer.frame.as_ref().unwrap().1;
                assert_eq!(plan.caret().is_some(), steady);
                let background = colorref(plan.palette.background);
                let color = if steady {
                    colorref(plan.palette.insertion_color())
                } else {
                    background
                };
                for y in at.top..at.bottom {
                    for x in at.left..at.right {
                        assert_eq!(GetPixel(dc, x, y), color, "pixel {x},{y}");
                    }
                    assert_eq!(GetPixel(dc, at.right, y), background);
                }
            });
        };
        sample(true);
        sample(true);
        // The host has not pumped a timer yet. Even an elapsed timer must
        // leave the mark intact until the private window handles it.
        std::thread::sleep(std::time::Duration::from_millis(140));
        sample(true);
        SendMessageW(hwnd, WM_TIMER, caret::TIMER, 0);
        let after = check_window(hwnd);
        assert_eq!((after.left, after.top), (at.left, at.top));
        sample(false);
        SendMessageW(hwnd, WM_CHAR, b' ' as usize, 0);
        check_window(hwnd);
        SetFocus(ptr::null_mut());
        SendMessageW(hwnd, WM_TIMER, caret::TIMER, 0);
        SendMessageW(hwnd, WM_PAINT, 0, 0);
        assert_ne!(current().hwndCaret, hwnd);
        sample(false);
    }
}

#[test]
fn native_picker_and_find_use_the_control_font_at_every_document_zoom() {
    use windows_sys::Win32::UI::WindowsAndMessaging::WM_GETFONT;
    let editor = Window::new("KernControlScale");
    let hwnd = editor.0;
    // SAFETY: native fields are children of this private window. Apply
    // settings directly to the model. No preferences are written.
    unsafe {
        SetFocus(hwnd);
        let mut previous_height = 0.;
        for dpi in [96, 144, 192] {
            change_dpi(hwnd, dpi);
            let mut expected = None;
            for em in [6., 16., 96.] {
                with_host(hwnd, |h| {
                    let mut config = h.app.config().clone();
                    config.font_size = em;
                    h.app.handle(Event::SettingsChanged(config));
                    assert_eq!(h.app.config().font_size, em);
                })
                .unwrap();
                dispatch(hwnd, Event::FindOpen);
                let query = GetDlgItem(hwnd, find::QUERY);
                let actual = SendMessageW(query, WM_GETFONT, 0, 0);
                let (find_height, status_height) = with_host(hwnd, |h| {
                    let font = h.app.state().metrics().base().base().inner().gdi_font();
                    assert_eq!(actual, font.ui_handle() as isize);
                    assert!(h.app.find_strip_height() > font.ui_height());
                    assert!(h.app.status_height() >= font.ui_height());
                    (h.app.find_strip_height(), h.app.status_height())
                })
                .unwrap();
                SendMessageW(query, WM_KEYDOWN, VK_ESCAPE.into(), 0);
                dispatch(hwnd, Event::CommandPaletteRequested);
                let shape = with_host(hwnd, |h| {
                    let font = h.app.state().metrics().base().base().inner().gdi_font();
                    let plan = h.app.paint_plan().overlay.unwrap();
                    let content = plan.rect.width - 2. * plan.text_margin;
                    assert!(plan.rows.len() >= 8, "{dpi} {em} {plan:?}");
                    for row in &plan.rows {
                        let detail = row.detail.as_ref().map_or(0., |s| font.ui_width(s));
                        assert!(row.height >= font.ui_height());
                        assert!(
                            plan.marker_width + font.ui_width(&row.label) + detail
                                <= content + 0.01
                        );
                    }
                    assert!(font.ui_width(&plan.footer) <= content + 0.01);
                    (
                        find_height,
                        status_height,
                        plan.header_height,
                        plan.rows.len(),
                        plan.rect,
                    )
                })
                .unwrap();
                assert_eq!(shape, *expected.get_or_insert(shape), "{dpi} {em}");
                let long = format!("{}👩🏽‍💻끝", "alpha ".repeat(120));
                dispatch(hwnd, Event::OverlayQueryChanged(long.clone()));
                let at = check_window(hwnd);
                with_host(hwnd, |h| {
                    let plan = &h.buffer.frame.as_ref().unwrap().1.overlay.as_ref().unwrap();
                    let font = h.app.state().metrics().base().base().inner().gdi_font();
                    assert!(plan.query.starts_with('…'));
                    assert!(plan.query.ends_with("👩🏽‍💻끝"));
                    assert_eq!(h.app.picker().unwrap().1.query(), long);
                    let end = plan.panel_rect().x
                        + plan.text_margin
                        + plan.marker_width
                        + font.ui_width(&plan.query);
                    assert_eq!(at.left, end.round() as i32);
                    assert!(
                        end + font.ui_width(&plan.count) + plan.text_margin
                            <= plan.panel_rect().right()
                    );
                })
                .unwrap();
                SendMessageW(hwnd, WM_IME_STARTCOMPOSITION, 0, 0);
                deliver_composition(hwnd, None, Some("한글".into()));
                let at = check_window(hwnd);
                let cell = with_host(hwnd, |h| composition_cell(h).unwrap()).unwrap();
                assert_eq!(
                    (at.left, at.top),
                    (cell.right().round() as i32, cell.y as i32)
                );
                SendMessageW(hwnd, WM_IME_ENDCOMPOSITION, 0, 0);
                dispatch(hwnd, Event::OverlayCancel);
            }
            let height = expected.unwrap().2;
            assert!(height > previous_height);
            previous_height = height;
        }
    }
}
