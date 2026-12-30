//! Real spelling dictionary, private window, native popup and pixels. The
//! production popup selection handler receives the ID read from the HMENU.
use super::*;
use crate::win32::spelling as spelling_host;
use kern_view::{Caret, Command};
use std::time::{Duration, Instant};
use windows_sys::Win32::{
    Graphics::Gdi::{GetDC, GetPixel, ReleaseDC},
    UI::WindowsAndMessaging::{DestroyMenu, GetMenuStringW, PeekMessageW, MF_BYCOMMAND, PM_REMOVE},
};

fn draw(hwnd: HWND, read: impl FnOnce(HDC, &Host)) {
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

unsafe fn resolve(hwnd: HWND, mouse: Option<(f32, f32)>) -> context::Popup {
    let start = Instant::now();
    if let Some(popup) = context::begin(hwnd, mouse, POINT::default()) {
        return popup;
    }
    let mut msg = MSG::default();
    loop {
        if PeekMessageW(
            &mut msg,
            hwnd,
            spelling_host::MENU_READY,
            spelling_host::MENU_READY,
            PM_REMOVE,
        ) != 0
        {
            if let Some(menu) = context::finish(hwnd, false) {
                eprintln!("On-demand menu suggestions {:?}", start.elapsed());
                return menu;
            }
        } else {
            assert!(start.elapsed() < Duration::from_secs(5), "no menu reply");
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

#[test]
#[ignore = "requires a native English dictionary"]
fn installed_spelling_menu_paints_and_corrects_only_on_explicit_choice() {
    let window = Window::new("KernTestSpelling");
    let hwnd = window.0;
    let raw = "😀 **speling** 한글\n\n~~~\nspeling\n~~~";
    let original = raw.find("speling").unwrap();
    // SAFETY: the private test window, HMENU and dispatch queue all
    // belong to this thread. No physical input or system clipboard.
    unsafe {
        with_host(hwnd, |host| {
            host.app.enable_desktop();
            host.app.state_mut().apply(Command::InsertPaste(raw.into()));
            host.app.state_mut().set_caret(Caret::before(original + 2));
        })
        .unwrap();
        let start = Instant::now();
        draw(hwnd, |_, host| assert!(host.spelling.issues().is_empty()));
        let mut msg = MSG::default();
        loop {
            if PeekMessageW(&mut msg, hwnd, 0, 0, PM_REMOVE) != 0 {
                DispatchMessageW(&msg);
                if msg.message == spelling_host::READY {
                    break;
                }
            } else {
                assert!(
                    start.elapsed() < Duration::from_secs(12),
                    "no spelling reply"
                );
                std::thread::sleep(Duration::from_millis(3));
            }
        }
        eprintln!("Spell result including debounce {:?}", start.elapsed());
        let mut mouse = None;
        draw(hwnd, |dc, host| {
            assert_eq!(host.app.text(), raw);
            let issues = host.spelling.issues();
            assert_eq!(issues.len(), 1, "{issues:?}");
            assert_eq!(issues[0].source, original..original + 7);
            let plan = host.app.paint_plan_with_spelling(issues);
            let line = plan.lines.iter().find(|l| !l.spelling.is_empty()).unwrap();
            let mark = line.spelling[0];
            mouse = Some((mark.x + mark.width / 2., line.y + line.height / 2.));
            let color = plan.palette.spelling_color();
            let native =
                u32::from(color.r) | (u32::from(color.g) << 8) | (u32::from(color.b) << 16);
            let mut pixels = 0;
            for y in (line.y + line.baseline - 2.) as i32..(line.y + line.height + 1.) as i32 {
                for x in mark.x.round() as i32..(mark.x + mark.width).round() as i32 {
                    if GetPixel(dc, x, y) == native {
                        pixels += 1;
                    }
                }
            }
            assert!(pixels > 10, "missing underline pixels: {pixels}");
        });
        assert!(resolve(hwnd, Some((790., 10.))).issue.is_none());
        // A canceled request owns no menu and any late wake-up is harmless.
        if context::begin(hwnd, mouse, POINT::default()).is_none() {
            SendMessageW(
                hwnd,
                windows_sys::Win32::UI::WindowsAndMessaging::WM_CANCELMODE,
                0,
                0,
            );
            assert!(with_host(hwnd, |h| h.pending_menu.is_none()).unwrap());
            assert!(context::finish(hwnd, true).is_none());
        }
        let context::Popup {
            issue: hit,
            choices: picks,
            ..
        } = resolve(hwnd, mouse);
        let context::Popup {
            issue: key,
            choices: stale,
            ..
        } = resolve(hwnd, None);
        assert_eq!(hit, key);
        let hit = hit.expect("spelling menu hit");
        let choice = hit.choices.iter().position(|s| s == "spelling").unwrap();
        let menu = context::build(Some(&hit)).unwrap();
        let id = (context::SUGGESTION + choice) as u32;
        let mut label = [0u16; 128];
        let n = GetMenuStringW(
            menu,
            id,
            label.as_mut_ptr(),
            label.len() as i32,
            MF_BYCOMMAND,
        );
        DestroyMenu(menu);
        assert_eq!(String::from_utf16_lossy(&label[..n as usize]), "spelling");
        context::activate(hwnd, id as i32, picks);
        assert_eq!(
            with_host(hwnd, |h| h.app.text()).unwrap(),
            raw.replacen("speling", "spelling", 1)
        );
        draw(hwnd, |_, h| assert!(h.spelling.issues().is_empty()));
        with_host(hwnd, |h| {
            h.app.state_mut().apply(Command::Undo);
        })
        .unwrap();
        context::activate(hwnd, id as i32, stale);
        assert_eq!(with_host(hwnd, |h| h.app.text()).unwrap(), raw);
        with_host(hwnd, |h| {
            h.app
                .state_mut()
                .set_caret(Caret::before(raw.rfind("speling").unwrap()))
        })
        .unwrap();
        draw(hwnd, |_, h| assert!(h.app.spelling_request().is_none()));
    }
}

#[test]
fn shift_f10_routes_to_the_editors_keyboard_context_menu() {
    use std::cell::Cell;
    use windows_sys::Win32::UI::{
        Input::KeyboardAndMouse::{GetKeyboardState, SetKeyboardState, VK_F10},
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::WM_KEYUP,
    };

    unsafe extern "system" fn probe(
        hwnd: HWND,
        msg: u32,
        wp: WPARAM,
        lp: LPARAM,
        _: usize,
        data: usize,
    ) -> LRESULT {
        if msg == WM_CONTEXTMENU {
            // SAFETY: the test owns this cell for the lifetime of the subclass.
            (*(data as *const Cell<bool>)).set(wp == hwnd as usize && lp == -1);
            return 0;
        }
        DefSubclassProc(hwnd, msg, wp, lp)
    }
    let received = Cell::new(false);
    let window = Window::new("KernTestKeyboardPopup");
    let hwnd = window.0;
    // SAFETY: the test thread owns a private keyboard queue and window.
    // Intercept only the popup notification so this test stays invisible.
    unsafe {
        assert_ne!(
            SetWindowSubclass(hwnd, Some(probe), 1, std::ptr::addr_of!(received) as usize),
            0
        );
        let mut saved = [0; 256];
        let mut shift = [0; 256];
        shift[VK_SHIFT as usize] = 0x80;
        assert_ne!(GetKeyboardState(saved.as_mut_ptr()), 0);
        assert_ne!(SetKeyboardState(shift.as_ptr()), 0);
        SendMessageW(hwnd, WM_KEYDOWN, VK_F10 as usize, 1);
        SendMessageW(hwnd, WM_KEYUP, VK_F10 as usize, 0xc0000001);
        let restored = SetKeyboardState(saved.as_ptr());
        RemoveWindowSubclass(hwnd, Some(probe), 1);
        assert_ne!(restored, 0);
    }
    assert!(received.get());
}
