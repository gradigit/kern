//! Native tests use a private window on the test thread, with no system
//! keystrokes, display setting changes, desktop clipboard access or user files.
mod clipboard_roundtrip;
mod clipboard_timing;
mod code_headers;
mod line_breaks;
mod spelling;
use super::*;
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows_sys::Win32::UI::WindowsAndMessaging::{SendMessageW, UnregisterClassW};

unsafe extern "system" fn test_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_CREATE {
        if attach_host(hwnd, Default::default()) {
            0
        } else {
            -1
        }
    } else {
        wndproc(hwnd, msg, wp, lp)
    }
}

fn draw(hwnd: HWND, read: impl FnOnce(HDC, &Host)) {
    use windows_sys::Win32::Graphics::Gdi::{GetDC, ReleaseDC};
    // SAFETY: this thread owns the hidden editor and compatible bitmap.
    unsafe {
        let screen = GetDC(hwnd);
        let dc = CreateCompatibleDC(screen);
        let bitmap = CreateCompatibleBitmap(screen, 900, 700);
        ReleaseDC(hwnd, screen);
        assert!(!dc.is_null() && !bitmap.is_null());
        let saved = SelectObject(dc, bitmap);
        with_host(hwnd, |host| {
            paint_frame(hwnd, dc, host);
            read(dc, host);
        })
        .unwrap();
        SelectObject(dc, saved);
        DeleteObject(bitmap);
        DeleteDC(dc);
    }
}

struct Window(HWND, Vec<u16>);

impl Window {
    fn new(name: &str) -> Self {
        // SAFETY: registering and owning a private class on this thread. Its
        // null-terminated name outlives the window, which Drop destroys.
        unsafe {
            let class = wide(name);
            let instance = GetModuleHandleW(ptr::null());
            let descriptor = WNDCLASSW {
                hInstance: instance,
                lpfnWndProc: Some(test_proc),
                lpszClassName: class.as_ptr(),
                ..Default::default()
            };
            assert_ne!(RegisterClassW(&descriptor), 0);
            let hwnd = CreateWindowExW(
                0,
                class.as_ptr(),
                class.as_ptr(),
                WS_OVERLAPPEDWINDOW | WS_VSCROLL,
                10,
                10,
                840,
                680,
                ptr::null_mut(),
                ptr::null_mut(),
                instance,
                ptr::null(),
            );
            assert!(!hwnd.is_null(), "create native test editor");
            Self(hwnd, class)
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: this test is the sole owner and runs on the creating thread.
        unsafe {
            DestroyWindow(self.0);
            UnregisterClassW(self.1.as_ptr(), GetModuleHandleW(ptr::null()));
        }
    }
}

#[test]
fn changing_the_scroll_range_keeps_the_editor_width_stable() {
    let window = Window::new("KernTestScrollRange");
    let hwnd = window.0;
    // SAFETY: the test owns the window and the output rect.
    unsafe {
        let width = || {
            let mut rect = RECT::default();
            assert_ne!(GetClientRect(hwnd, &mut rect), 0);
            rect.right - rect.left
        };
        let initial = width();
        for max in [200.0, 2400.0, 200.0] {
            apply_scroll_info(
                hwnd,
                ScrollMetrics {
                    max,
                    page: 200.0,
                    position: 0.0,
                },
            );
            assert_eq!(width(), initial);
        }
    }
}

#[test]
fn dpi_messages_rebuild_the_native_fonts_and_keep_the_selection() {
    let window = Window::new("KernTestDpi");
    let hwnd = window.0;
    // SAFETY: synchronous messages to the private test window. The supplied
    // suggested rectangle remains alive throughout SendMessageW.
    unsafe {
        dispatch(hwnd, Event::Text("# Header\n\nSome 한글 text.".into()));
        let original = with_host(hwnd, |h| (h.app.text(), h.app.state().selection())).unwrap();
        let mut heights = Vec::new();
        for dpi in [96usize, 144, 192, 96] {
            let suggested = RECT {
                left: 10,
                top: 10,
                right: 850,
                bottom: 690,
            };
            SendMessageW(
                hwnd,
                WM_DPICHANGED,
                dpi | (dpi << 16),
                (&suggested as *const RECT) as isize,
            );
            with_host(hwnd, |h| {
                assert_eq!(h.app.dpi(), dpi as u32);
                let metrics = h.app.state().metrics();
                let native = metrics.base().base().inner();
                assert_eq!(native.gdi_font().dpi(), dpi as u32);
                if let Some(dwrite) = native.dwrite() {
                    assert_eq!(dwrite.dpi(), dpi as u32);
                }
                assert_eq!((h.app.text(), h.app.state().selection()), original);
                heights.push(metrics.line_height());
            })
            .unwrap();
        }
        assert!(
            heights[0] < heights[1] && heights[1] < heights[2],
            "{heights:?}"
        );
        assert_eq!(heights[0], heights[3]);
    }
}

#[test]
fn native_composition_commits_then_updates_and_recovers_from_cancellation() {
    let window = Window::new("KernTestIme");
    let hwnd = window.0;
    // SAFETY: synchronous input only to our own window. This supplies the
    // strings at the IMM boundary and does not depend on an installed IME.
    unsafe {
        SendMessageW(hwnd, WM_IME_STARTCOMPOSITION, 0, 0);
        deliver_composition(hwnd, None, Some("하".into()));
        deliver_composition(hwnd, Some("한".into()), Some("ㄱ".into()));
        with_host(hwnd, |h| {
            assert_eq!(h.app.text(), "한");
            assert_eq!(h.app.state().composition().unwrap().text, "ㄱ");
        })
        .unwrap();
        SendMessageW(hwnd, WM_IME_CHAR, '한' as usize, 0);
        SendMessageW(hwnd, WM_CHAR, '한' as usize, 0);
        deliver_composition(hwnd, Some("글".into()), Some(String::new()));
        SendMessageW(hwnd, WM_IME_ENDCOMPOSITION, 0, 0);
        SendMessageW(hwnd, WM_IME_STARTCOMPOSITION, 0, 0);
        deliver_composition(hwnd, None, Some("cancel".into()));
        SendMessageW(hwnd, WM_IME_COMPOSITION, 0, 0);
        with_host(hwnd, |h| {
            assert_eq!(h.app.text(), "한글");
            assert!(h.app.state().composition().is_none());
            assert!(!h.ime.is_composing());
        })
        .unwrap();
        SendMessageW(hwnd, WM_IME_STARTCOMPOSITION, 0, 0);
        SendMessageW(hwnd, WM_KILLFOCUS, 0, 0);
        SendMessageW(hwnd, WM_SETFOCUS, 0, 0);
        with_host(hwnd, |h| {
            assert_eq!(h.ime.handle(ImeMessage::Char), ImeTransition::Pass)
        })
        .unwrap();
    }
}

#[test]
fn native_picker_ime_anchors_to_the_filter_and_suppresses_character_echoes() {
    let window = Window::new("KernPickerIme");
    let hwnd = window.0;
    let source = "# Intro\n\n## 한글";
    // SAFETY: the test thread owns this hidden window. Only the IMM string
    // payload is injected. The surrounding messages go through its WndProc.
    unsafe {
        with_host(hwnd, |host| {
            host.app.open_text(std::env::current_exe().unwrap(), source);
        })
        .unwrap();
        for page in ["commands", "outline", "recent"] {
            if page == "outline" {
                dispatch(hwnd, Event::OutlineRequested);
            } else {
                dispatch(hwnd, Event::CommandPaletteRequested);
                if page == "recent" {
                    dispatch(hwnd, Event::OverlayQueryChanged("Open recent file".into()));
                    dispatch(hwnd, Event::OverlayAccept);
                    with_host(hwnd, |h| assert!(h.app.quick_open().is_some())).unwrap();
                }
            }
            SendMessageW(hwnd, WM_IME_STARTCOMPOSITION, 0, 0);
            deliver_composition(hwnd, None, Some("ㅎ".into()));
            SendMessageW(hwnd, WM_KEYDOWN, 13, 0);
            with_host(hwnd, |h| {
                let query = h.app.paint_plan().overlay.unwrap();
                assert_eq!(query.query, "ㅎ", "{page}");
                let cell = composition_cell(h).unwrap();
                assert_eq!(cell.y, query.query_y.round());
                assert!(cell.x > query.rect.x && cell.right() < query.rect.right());
                assert!(cell.width > 0.);
                assert_eq!(h.app.picker().unwrap().1.query(), "");
            })
            .unwrap();
            deliver_composition(hwnd, Some("한".into()), Some("ㄱ".into()));
            SendMessageW(hwnd, WM_IME_CHAR, '한' as usize, 0);
            SendMessageW(hwnd, WM_CHAR, '한' as usize, 0);
            with_host(hwnd, |h| {
                assert_eq!(h.app.picker().unwrap().1.query(), "한");
                assert_eq!(h.app.paint_plan().overlay.unwrap().query, "한ㄱ");
            })
            .unwrap();
            deliver_composition(hwnd, Some("글".into()), None);
            SendMessageW(hwnd, WM_IME_ENDCOMPOSITION, 0, 0);
            with_host(hwnd, |h| {
                assert_eq!(h.app.picker().unwrap().1.query(), "한글");
                assert!(composition_cell(h).is_none());
                assert_eq!(h.app.text(), source);
                assert!(!h.app.is_dirty());
            })
            .unwrap();
            dispatch(hwnd, Event::OverlayCancel);
        }
    }
}

/// Exercise the installed input method using a private context. No messages
/// are manufactured for this test and no global keystrokes are generated.
#[test]
#[ignore = "requires the Korean IME and a desktop with working IMM composition"]
fn korean_imm_round_trip() {
    use std::time::{Duration, Instant};
    use windows_sys::Win32::UI::Input::Ime::{
        ImmAssociateContext, ImmCreateContext, ImmDestroyContext, ImmIsIME,
        ImmSetCompositionStringW, CPS_COMPLETE, SCS_SETSTR,
    };
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyboardLayout;
    use windows_sys::Win32::UI::WindowsAndMessaging::{PeekMessageW, PM_REMOVE};

    fn pump() {
        let until = Instant::now() + Duration::from_millis(250);
        let mut msg = MSG::default();
        while Instant::now() < until {
            // SAFETY: consume only the messages queued to this test thread.
            unsafe {
                if PeekMessageW(&mut msg, ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                } else {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        }
    }

    let window = Window::new("KernTestKorean");
    let hwnd = window.0;
    // SAFETY: all handles are owned by this thread and the input method
    // only sees the private input context during the test. Restore the
    // default context before destroying the private one.
    unsafe {
        let keyboard = GetKeyboardLayout(0);
        assert_eq!(
            keyboard as usize & 0xffff,
            0x0412,
            "select Korean before running this probe"
        );
        assert_ne!(ImmIsIME(keyboard), 0);
        let context = ImmCreateContext();
        assert!(!context.is_null());
        struct PrivateInput(HWND, HIMC, HIMC);
        impl Drop for PrivateInput {
            fn drop(&mut self) {
                // SAFETY: declared after the test window and destroyed first.
                unsafe {
                    ImmAssociateContext(self.0, self.1);
                    ImmDestroyContext(self.2);
                }
            }
        }
        let _guard = PrivateInput(hwnd, ImmAssociateContext(hwnd, context), context);
        SetFocus(hwnd);
        pump();
        let input: Vec<u16> = "한글".encode_utf16().collect();
        let compose = || {
            let accepted = ImmSetCompositionStringW(
                context,
                SCS_SETSTR,
                input.as_ptr().cast(),
                (input.len() * 2) as u32,
                ptr::null(),
                0,
            );
            pump();
            assert_ne!(accepted, 0);
            assert_eq!(
                read_composition_string(context, GCS_COMPSTR).as_deref(),
                Some("한글")
            );
        };
        let finish = |operation| {
            assert_ne!(ImmNotifyIME(context, NI_COMPOSITIONSTR, operation, 0), 0);
            pump();
        };
        compose();
        let composing = with_host(hwnd, |h| h.app.state().composition().cloned()).flatten();
        assert_eq!(composing.unwrap().text, "한글");
        finish(CPS_COMPLETE);
        assert_eq!(with_host(hwnd, |h| h.app.text()).unwrap(), "한글");
        eprintln!("Korean IME document committed once");
        with_host(hwnd, |h| {
            h.app.open_text(std::env::current_exe().unwrap(), "# 한글")
        })
        .unwrap();

        for page in ["commands", "outline", "recent"] {
            if page == "outline" {
                dispatch(hwnd, Event::OutlineRequested);
            } else {
                dispatch(hwnd, Event::CommandPaletteRequested);
                if page == "recent" {
                    dispatch(hwnd, Event::OverlayQueryChanged("Open recent file".into()));
                    dispatch(hwnd, Event::OverlayAccept);
                    with_host(hwnd, |h| assert!(h.app.quick_open().is_some())).unwrap();
                }
            }
            for operation in [CPS_CANCEL, CPS_COMPLETE] {
                compose();
                let cell = with_host(hwnd, |h| {
                    let plan = h.app.paint_plan().overlay.unwrap();
                    assert_eq!(plan.query, "한글");
                    assert_eq!(h.app.picker().unwrap().1.query(), "");
                    assert!(h.app.state().composition().is_none());
                    composition_cell(h).unwrap()
                })
                .unwrap();
                use windows_sys::Win32::UI::Input::Ime::ImmGetCandidateWindow;
                let mut form = CANDIDATEFORM::default();
                let positioned = ImmGetCandidateWindow(context, 0, &mut form);
                eprintln!("Korean IME {page} operation={operation} cell={cell:?} IMM={positioned} candidate=({},{})", form.ptCurrentPos.x, form.ptCurrentPos.y);
                if positioned != 0 {
                    assert_eq!(form.dwStyle, CFS_EXCLUDE);
                    assert_eq!(form.ptCurrentPos.x, cell.x as i32);
                    assert_eq!(form.ptCurrentPos.y, cell.y as i32);
                    assert!(form.rcArea.right >= cell.right() as i32);
                    assert!(form.rcArea.bottom >= cell.bottom() as i32);
                }
                finish(operation);
                with_host(hwnd, |h| {
                    let expected = if operation == CPS_CANCEL {
                        ""
                    } else {
                        "한글"
                    };
                    assert_eq!(h.app.picker().unwrap().1.query(), expected);
                    assert!(composition_cell(h).is_none());
                    assert_eq!(h.app.text(), "# 한글");
                    assert!(!h.app.is_dirty());
                })
                .unwrap();
            }
            dispatch(hwnd, Event::OverlayCancel);
        }
    }
}

#[test]
fn find_native_controls_keep_selection_and_edit_the_document_only_on_replace() {
    use windows_sys::Win32::UI::Controls::{EM_GETSEL, EM_SETSEL};
    use windows_sys::Win32::UI::WindowsAndMessaging::GetDlgItem;
    let window = Window::new("KernTestFindControls");
    let hwnd = window.0;
    // SAFETY: the control handles belong to this thread's private editor,
    // all messages are synchronous and use value arguments.
    unsafe {
        dispatch(hwnd, Event::Text("first 한글 next".into()));
        dispatch(hwnd, Event::FindOpen);
        let query = GetDlgItem(hwnd, find::QUERY);
        assert!(!query.is_null());
        dispatch(hwnd, Event::FindQueryChanged("first 🙂한 last".into()));
        SendMessageW(query, EM_SETSEL, 9, 9);
        find::delete_word(query, true);
        assert_eq!(
            with_host(hwnd, |h| h.app.find().unwrap().query().to_owned()).unwrap(),
            "first  last"
        );
        SendMessageW(query, EM_SETSEL, 6, 6);
        find::delete_word(query, false);
        assert_eq!(
            with_host(hwnd, |h| h.app.find().unwrap().query().to_owned()).unwrap(),
            "first "
        );
        dispatch(hwnd, Event::FindQueryChanged(String::new()));
        for unit in "한x".encode_utf16() {
            SendMessageW(query, WM_CHAR, unit as usize, 0);
        }
        SendMessageW(query, EM_SETSEL, 1, 2);
        SendMessageW(query, WM_CHAR, '글' as usize, 0);
        SendMessageW(query, EM_SETSEL, 0, 1);
        dispatch(
            hwnd,
            Event::Resize {
                width: 520.0,
                height: 440.0,
            },
        );
        assert_eq!(SendMessageW(query, EM_GETSEL, 0, 0), 1 << 16);
        with_host(hwnd, |h| {
            let bar = h.app.find().unwrap();
            assert_eq!(bar.query(), "한글");
            assert_eq!(bar.match_count(), 1);
            assert_eq!(h.app.text(), "first 한글 next");
        })
        .unwrap();
        SendMessageW(query, WM_KEYDOWN, VK_TAB.into(), 0);
        let replace = GetDlgItem(hwnd, find::REPLACE);
        assert!(!replace.is_null());
        SendMessageW(replace, WM_CHAR, 'K' as usize, 0);
        SendMessageW(replace, WM_KEYDOWN, VK_RETURN.into(), 0);
        SendMessageW(replace, WM_KEYDOWN, VK_ESCAPE.into(), 0);
        assert!(GetDlgItem(hwnd, find::QUERY).is_null());
        assert!(GetDlgItem(hwnd, find::REPLACE).is_null());
        assert_eq!(with_host(hwnd, |h| h.app.text()).unwrap(), "first K next");
        SendMessageW(hwnd, WM_COMMAND, 201, 0);
        assert_eq!(
            with_host(hwnd, |h| h.app.text()).unwrap(),
            "first 한글 next"
        );
    }
}

#[test]
fn context_menu_follows_selection_and_the_third_windows_press_selects_the_line() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetMenuState, MF_BYCOMMAND, MF_GRAYED};
    let window = Window::new("KernTestContext");
    let hwnd = window.0;
    // SAFETY: the menu and the private editor belong to this test thread.
    unsafe {
        let popup = context::build(None, None).unwrap();
        let enabled = |id| {
            let flags = GetMenuState(popup, id, MF_BYCOMMAND);
            assert_ne!(flags, u32::MAX, "missing menu id {id}");
            flags & MF_GRAYED == 0
        };
        context::refresh(hwnd, popup);
        assert!(!enabled(201) && !enabled(203) && !enabled(204));
        assert!(enabled(206) && enabled(214) && enabled(301));
        dispatch(hwnd, Event::Text("alpha beta".into()));
        let xy = with_host(hwnd, |host| {
            let plan = host.app.paint_plan();
            let line = plan.lines.first().unwrap();
            let x = (line.x + 3.0) as isize;
            let y = (line.y + line.height * 0.5) as isize;
            x | (y << 16)
        })
        .unwrap();
        for message in [WM_LBUTTONDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN] {
            SendMessageW(hwnd, message, 1, xy);
            SendMessageW(hwnd, WM_LBUTTONUP, 0, xy);
            if message == WM_LBUTTONDBLCLK {
                assert_eq!(
                    with_host(hwnd, |h| h.app.state().selected_source()).unwrap(),
                    "alpha"
                );
            }
        }
        assert_eq!(
            with_host(hwnd, |h| h.app.state().selected_source()).unwrap(),
            "alpha beta"
        );
        context::refresh(hwnd, popup);
        assert!(enabled(201) && enabled(203) && enabled(204) && enabled(205));
        assert!(!enabled(202));
        DestroyMenu(popup);
        SendMessageW(hwnd, WM_COMMAND, 301, 0);
        assert_eq!(with_host(hwnd, |h| h.app.text()).unwrap(), "**alpha beta**");
    }
}

#[test]
fn shaped_word_hits_and_word_delete_use_the_visible_link_label() {
    let w = Window::new("KernTestWordHit");
    let hwnd = w.0;
    let source = "start [pre**view**er](https://example.org/a/b) next";
    // SAFETY: all mouse messages target this private test window. The key
    // events enter its ordinary dispatcher without changing system key state.
    unsafe {
        let point = with_host(hwnd, |host| {
            host.app.open_text("words.md".into(), source);
            let state = host.app.state_mut();
            state.set_reveal_syntax(false);
            let line = state.layout().line(0).unwrap();
            let target = source.find("view").unwrap();
            let run = state
                .line_stops(0)
                .unwrap()
                .segment_iter()
                .find(|s| s.source.contains(&target))
                .unwrap();
            let x = line.x + run.x + run.advance * 0.75;
            let y = state.line_y(line.y) + line.height * 0.5 - state.scroll();
            x as isize | ((y as isize) << 16)
        })
        .unwrap();
        SendMessageW(hwnd, WM_LBUTTONDBLCLK, 1, point);
        SendMessageW(hwnd, WM_LBUTTONUP, 0, point);
        let selected = with_host(hwnd, |host| host.app.state().selected_text()).unwrap();
        assert_eq!(selected, "previewer");
        with_host(hwnd, |host| {
            host.app.state_mut().set_caret(kern_view::Caret::before(0))
        });
        let ctrl = |key| dispatch(hwnd, Event::Key(KeyEvent::new(key).with(Modifiers::CTRL)));
        ctrl(Key::Right);
        ctrl(Key::Right);
        assert_eq!(
            with_host(hwnd, |h| h.app.state().caret().offset),
            source.find("next")
        );
        ctrl(Key::Backspace);
        assert_eq!(with_host(hwnd, |h| h.app.text()).unwrap(), "start next");
        ctrl(Key::Char('z'));
        assert_eq!(with_host(hwnd, |h| h.app.text()).unwrap(), source);
    }
}

#[test]
fn captured_selection_scrolls_while_stationary_and_stops_on_release_or_lost_capture() {
    use std::time::{Duration, Instant};
    use windows_sys::Win32::UI::WindowsAndMessaging::{PeekMessageW, PM_REMOVE};
    let window = Window::new("KernTestDragScroll");
    let hwnd = window.0;
    let xy = |x: i32, y: i32| ((y as u16 as usize) << 16 | x as u16 as usize) as LPARAM;
    // SAFETY: the HWND and message queue are private to this test thread.
    unsafe {
        let (press, bottom) = with_host(hwnd, |host| {
            host.app
                .open_text("drag.md".into(), &"alpha beta gamma\n\n".repeat(500));
            let line = &host.app.paint_plan().lines[0];
            let x = (line.x + 7.) as i32;
            (
                xy(x, (line.y + line.height * 0.5) as i32),
                xy(x, host.app.state().viewport_height() as i32 + 35),
            )
        })
        .unwrap();
        let snapshot = || {
            with_host(hwnd, |host| {
                (
                    host.app.state().scroll(),
                    host.app.state().selection().range(),
                    host.drag_scroll.is_some(),
                )
            })
            .unwrap()
        };
        SendMessageW(hwnd, WM_LBUTTONDBLCLK, 1, press);
        assert_eq!(snapshot().1, 0..5);
        assert_eq!(GetCapture(), hwnd);
        SendMessageW(hwnd, WM_MOUSEMOVE, 1, bottom);
        let initial = snapshot();
        assert!(initial.0 > 0. && initial.2, "{initial:?}");
        // No more movement. Wait for a real Win32 timer on just this HWND.
        let until = Instant::now() + Duration::from_secs(3);
        let mut message = MSG::default();
        while snapshot().0 <= initial.0 && Instant::now() < until {
            if PeekMessageW(&mut message, hwnd, WM_TIMER, WM_TIMER, PM_REMOVE) != 0 {
                DispatchMessageW(&message);
            } else {
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        let next = snapshot();
        assert!(
            next.0 > initial.0 && next.1.end > initial.1.end,
            "{initial:?} -> {next:?}"
        );
        assert_eq!(next.1.start, 0);
        SendMessageW(hwnd, WM_MOUSEMOVE, 1, press);
        assert!(!snapshot().2);
        SendMessageW(hwnd, WM_MOUSEMOVE, 1, bottom);
        assert!(snapshot().2);
        SendMessageW(hwnd, WM_LBUTTONUP, 0, bottom);
        let done = snapshot();
        assert!(!done.2);
        SendMessageW(hwnd, WM_TIMER, drag::TIMER, 0);
        assert_eq!(snapshot(), done);

        SendMessageW(hwnd, WM_LBUTTONDOWN, 1, press);
        SendMessageW(hwnd, WM_MOUSEMOVE, 1, xy(25, -25));
        assert!(snapshot().2);
        ReleaseCapture();
        let cancelled = snapshot();
        assert!(!cancelled.2);
        SendMessageW(hwnd, WM_TIMER, drag::TIMER, 0);
        SendMessageW(hwnd, WM_MOUSEMOVE, 1, bottom);
        assert_eq!(snapshot(), cancelled);
    }
}

#[test]
fn native_view_menu_tracks_the_active_projection_without_dirtying_the_file() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetMenu, GetMenuState, GetSubMenu, MF_BYCOMMAND, MF_CHECKED,
    };
    let window = Window::new("KernTestSource");
    let hwnd = window.0;
    // SAFETY: the menu belongs to the private window on this thread.
    unsafe {
        install_menu(hwnd);
        let view = GetSubMenu(GetMenu(hwnd), 3);
        assert!(!view.is_null());
        for expected in [false, true, false] {
            SendMessageW(hwnd, WM_INITMENUPOPUP, view as usize, 3);
            let flags = GetMenuState(view, 501, MF_BYCOMMAND);
            assert_ne!(flags, u32::MAX);
            assert_eq!(flags & MF_CHECKED != 0, expected);
            assert_eq!(
                with_host(hwnd, |h| (
                    h.app.state().index().is_source(),
                    h.app.is_dirty()
                )),
                Some((expected, false))
            );
            SendMessageW(hwnd, WM_COMMAND, 501, 0);
        }
    }
}

#[test]
fn all_menu_chords_reach_the_same_key_from_windows_without_eating_altgr() {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_OEM_MINUS, VK_OEM_PLUS};
    for item in crate::menu::MENUS.iter().flat_map(|(_, items)| *items) {
        let event = crate::menu::shortcut(item.id).unwrap();
        let vk = match event.key {
            Key::Char(',') => VK_OEM_COMMA,
            Key::Char('=') => VK_OEM_PLUS,
            Key::Char('-') => VK_OEM_MINUS,
            Key::Char(c) if c.is_ascii_alphanumeric() => c.to_ascii_uppercase() as u16,
            other => panic!("missing virtual key for {other:?}"),
        };
        assert_eq!(
            key_from_vk(vk, event.modifiers),
            Some(event.key),
            "{}",
            item.label()
        );
        assert_eq!(key_from_vk(vk, Modifiers::NONE), None);
        assert_eq!(
            key_from_vk(
                vk,
                Modifiers {
                    ctrl: true,
                    alt: true,
                    shift: false
                }
            ),
            None
        );
    }
}

#[test]
fn drop_preserves_long_unicode_paths_and_multi_file_order() {
    use windows_sys::Win32::UI::Shell::DROPFILES;

    let filename = format!("C:\\{}한글🙂 note.md", "nested\\".repeat(40));
    for many in [false, true] {
        let mut paths = wide(&filename);
        if many {
            paths.extend(wide("C:\\second.md"));
        }
        paths.push(0);
        let header = std::mem::size_of::<DROPFILES>();
        // SAFETY: this test allocates the entire DROPFILES plus the
        // double-NUL-terminated UTF-16 list, then transfers it to DragFinish.
        let result = unsafe {
            let handle = GlobalAlloc(GMEM_MOVEABLE, header + paths.len() * 2);
            assert!(!handle.is_null());
            let data = GlobalLock(handle) as *mut u8;
            assert!(!data.is_null());
            data.cast::<DROPFILES>().write(DROPFILES {
                pFiles: header as u32,
                fWide: 1,
                ..DROPFILES::default()
            });
            ptr::copy_nonoverlapping(paths.as_ptr(), data.add(header).cast::<u16>(), paths.len());
            GlobalUnlock(handle);
            let result = frame::dropped_files(handle);
            DragFinish(handle);
            result
        };
        let mut expected = vec![PathBuf::from(&filename)];
        if many {
            expected.push(PathBuf::from("C:\\second.md"));
        }
        assert_eq!(result, expected);
    }
}

/// Exercise the same private DC the native paint loop uses. Compare a
/// partial update with a forced full repaint, including anti-aliased edges.
#[test]
fn retained_frame_equals_fresh_pixels_after_typing_and_undo() {
    use windows_sys::Win32::Graphics::Gdi::{
        CreateDIBSection, GdiFlush, GetDC, ReleaseDC, BITMAPINFO, BI_RGB, DIB_RGB_COLORS,
    };
    let window = Window::new("KernRetainedFrame");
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
            paint_frame(hwnd, out, host);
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
                    changes.push((row, count));
                }
            }
            assert!(
                changes.is_empty(),
                "{operation}, pixel differences by scan line: {changes:?}"
            );
        };
        with_host(hwnd, |host| {
            host.app.handle(Event::Text("# Notes\n\nKern **bold** and `inline`.\n\n- [x] Read\n- [ ] Edit\n\n> Callout\n\n```rust\nlet x = true;\n```".into()));
            host.app.state_mut().set_caret(kern_view::Caret::before(11));
            let original=capture(host);
            assert!(original.windows(2).any(|pair| pair[0]!=pair[1]));
            host.app.handle(Event::Text("한".into()));
            let partial=capture(host);
            assert_ne!(original.iter().zip(&partial).filter(|(a,b)|a!=b).count(), 0);
            host.buffer.frame=None;
            let full=capture(host);
            compare(&partial,&full,"partial frame diverged");
            host.app.state_mut().apply(kern_view::Command::Undo);
            let restored=capture(host);
            compare(&restored,&original,"undo left stale pixels");
        }).unwrap();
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
