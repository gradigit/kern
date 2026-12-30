//! The test window owns its keyboard queue and a private clipboard.
use super::*;
use crate::BlockPaint;
use kern_view::{Caret, Command, Rect};
use windows_sys::Win32::{
    Graphics::Gdi::GetPixel,
    UI::{
        Controls::WM_MOUSELEAVE,
        WindowsAndMessaging::{GetMenuStringW, MF_BYCOMMAND},
    },
};

fn headers(host: &Host) -> Vec<(Rect, bool)> {
    host.app
        .paint_plan()
        .lines
        .into_iter()
        .flat_map(|l| l.markers)
        .filter_map(|m| match m {
            BlockPaint::CodeHeader { copy, copied, .. } => Some((copy, copied)),
            _ => None,
        })
        .collect()
}

#[test]
fn code_headers_copy_feedback_and_language_tooltip_follow_dpi_and_pointer() {
    let window = Window::new("KernTestCodeHeaders");
    let hwnd = window.0;
    let tag = "My-Custom-Language-Name-Longer-Than-The-Available-Space-Rust";
    let raw = format!("~~~{tag} more\nfirst\n~~~\n\n> ~~~ts\n> second\n> ~~~");
    let first = raw.find("first").unwrap();
    let second = raw.find("second").unwrap();
    // SAFETY: all messages and handles below belong to the private test
    // window on this thread. No desktop input or system clipboard writes.
    unsafe {
        with_host(hwnd, |h| {
            h.app.enable_desktop();
            h.app.state_mut().apply(Command::InsertPaste(raw.clone()));
            h.app.state_mut().set_caret(Caret::before(first));
        })
        .unwrap();
        for dpi in [96usize, 144, 192, 96] {
            let suggested = RECT {
                left: 10,
                top: 10,
                right: 400,
                bottom: 690,
            };
            SendMessageW(
                hwnd,
                WM_DPICHANGED,
                dpi | (dpi << 16),
                std::ptr::addr_of!(suggested) as isize,
            );
            draw(hwnd, |dc, h| {
                let controls = headers(h);
                assert_eq!(controls.len(), 1);
                let button = controls[0].0;
                assert!(button.bottom() <= h.app.state().caret_rect().unwrap().y);
                let left = button.x.round() as i32;
                let right = button.right().round() as i32;
                let top = button.y.round() as i32;
                let bottom = button.bottom().round() as i32;
                let sample = GetPixel(dc, left + 4, (top + bottom) / 2);
                let mut ink = 0;
                for y in top + 2..bottom - 2 {
                    for x in left + 6..right - 6 {
                        ink += usize::from(GetPixel(dc, x, y) != sample);
                    }
                }
                assert!(ink > 10, "Copy missing at DPI {dpi}: {ink}");
            });
            code::tips::sync(hwnd);
            assert_eq!(
                with_host(hwnd, |h| h.tips.as_ref().unwrap().registered()).unwrap(),
                [tag]
            );
        }
        let popup = context::begin(hwnd, None, POINT::default()).unwrap();
        let (target, label) = popup.code.unwrap();
        assert_eq!(label, tag);
        let menu = context::build(None, Some(&label)).unwrap();
        let mut text = [0u16; 180];
        let length = GetMenuStringW(
            menu,
            context::COPY_CODE as u32,
            text.as_mut_ptr(),
            180,
            MF_BYCOMMAND,
        );
        DestroyMenu(menu);
        assert_eq!(
            String::from_utf16_lossy(&text[..length as usize]),
            format!("Copy code — {tag}")
        );
        assert!(set_clipboard(hwnd, "previous"));
        assert!(!code::copy(hwnd, target, "unpublishable\0text"));
        assert_eq!(clipboard::read(hwnd, true).as_deref(), Some("previous"));
        assert!(!with_host(hwnd, |h| headers(h)[0].1).unwrap());
        let sel = with_host(hwnd, |h| h.app.state().selection()).unwrap();
        let at = with_host(hwnd, |h| {
            let state = h.app.state();
            let line = state.layout().caret_rect(second).unwrap();
            state.line_y(line.y) + line.height * 0.5
        })
        .unwrap();
        let xy = |x: f32, y: f32| (x.round() as isize) | ((y.round() as isize) << 16);
        SendMessageW(hwnd, WM_MOUSEMOVE, 0, xy(120., at));
        let controls = with_host(hwnd, |h| headers(h)).unwrap();
        assert_eq!(controls.len(), 2);
        let copy = controls[1].0;
        let hit = xy(copy.x + 4., copy.y + 4.);
        SendMessageW(hwnd, WM_MOUSEMOVE, 0, hit);
        SendMessageW(hwnd, WM_LBUTTONDOWN, 1, hit);
        SendMessageW(hwnd, WM_LBUTTONUP, 0, hit);
        assert_eq!(clipboard::read(hwnd, true).unwrap(), "second\r\n");
        with_host(hwnd, |h| {
            let controls = headers(h);
            assert!(!controls[0].1 && controls[1].1);
            assert_eq!(h.app.state().selection(), sel);
            assert_eq!(h.app.text(), raw);
        })
        .unwrap();
        SendMessageW(hwnd, WM_MOUSELEAVE, 0, 0);
        assert_eq!(with_host(hwnd, |h| headers(h).len()).unwrap(), 2);
        std::thread::sleep(std::time::Duration::from_millis(130));
        SendMessageW(hwnd, WM_TIMER, code::LEAVE, 0);
        assert_eq!(with_host(hwnd, |h| headers(h).len()).unwrap(), 1);
        dispatch(hwnd, Event::CopyCode(target));
        assert_eq!(clipboard::read(hwnd, true).unwrap(), "first\r\n");
        assert!(with_host(hwnd, |h| headers(h)[0].1).unwrap());
        std::thread::sleep(std::time::Duration::from_millis(1010));
        SendMessageW(hwnd, WM_TIMER, code::FEEDBACK, 0);
        assert!(!with_host(hwnd, |h| headers(h)[0].1).unwrap());
        with_host(hwnd, |h| h.app.state_mut().set_caret(Caret::before(second))).unwrap();
        draw(hwnd, |_, _| {});
        code::tips::sync(hwnd);
        assert!(with_host(hwnd, |h| h.tips.as_ref().unwrap().registered())
            .unwrap()
            .is_empty());
    }
}

#[cfg(feature = "uia")]
#[test]
fn code_headers_uia_hit_range_invoke_and_reject_old_request() {
    use windows::core::Interface;
    use windows::Win32::System::{
        Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED},
        Ole::{SafeArrayDestroy, SafeArrayGetUBound},
        Variant::VariantClear,
    };
    use windows::Win32::UI::Accessibility::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::{PeekMessageW, PM_REMOVE};
    struct Com;
    impl Drop for Com {
        fn drop(&mut self) {
            // SAFETY: balanced test apartment on this thread.
            unsafe { CoUninitialize() }
        }
    }
    // SAFETY: the private test owns its HWND, COM apartment and clipboard.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
        let _com = Com;
        let window = Window::new("KernCodeButtonUIA");
        let hwnd = window.0;
        let text = "한🙂\n\n~~~ts\nfirst\n~~~\n\n> ~~~Rust\n> second\n> ~~~";
        let root = with_host(hwnd, |h| {
            h.app.enable_desktop();
            h.app.state_mut().apply(Command::InsertPaste(text.into()));
            h.app
                .state_mut()
                .set_caret(Caret::before(text.find("first").unwrap()));
            h.a11y.set_origin(12, 38);
            h.a11y.root_provider(&h.app).unwrap()
        })
        .unwrap();
        let next = with_host(hwnd, |h| {
            let state = h.app.state();
            let line = state
                .layout()
                .caret_rect(text.find("second").unwrap())
                .unwrap();
            state.line_y(line.y) + line.height / 2.
        })
        .unwrap();
        SendMessageW(hwnd, WM_MOUSEMOVE, 0, 120 | ((next.round() as isize) << 16));
        let fragment: IRawElementProviderFragment = root.cast().unwrap();
        let owner: IRawElementProviderFragmentRoot = root.cast().unwrap();
        let first = fragment.Navigate(NavigateDirection_FirstChild).unwrap();
        let second = first.Navigate(NavigateDirection_NextSibling).unwrap();
        let second_el: IRawElementProviderSimple = second.cast().unwrap();
        let rect = second.BoundingRectangle().unwrap();
        let hit: IRawElementProviderSimple = owner
            .ElementProviderFromPoint(rect.left + 1., rect.top + 1.)
            .unwrap()
            .cast()
            .unwrap();
        let read = |el: &IRawElementProviderSimple, property| {
            let mut v = el.GetPropertyValue(property).unwrap();
            let value = v.Anonymous.Anonymous.Anonymous.bstrVal.to_string();
            VariantClear(&mut v).unwrap();
            value
        };
        assert_eq!(read(&hit, UIA_NamePropertyId), "Copy code — Rust");
        let prev: IRawElementProviderSimple = second
            .Navigate(NavigateDirection_PreviousSibling)
            .unwrap()
            .cast()
            .unwrap();
        assert_eq!(read(&prev, UIA_NamePropertyId), "Copy code — ts");
        let document: ITextProvider = root.cast().unwrap();
        let all = document.DocumentRange().unwrap();
        let children = all.GetChildren().unwrap();
        assert_eq!(SafeArrayGetUBound(children, 1).unwrap(), 1);
        SafeArrayDestroy(children).unwrap();
        let range = document.RangeFromChild(&second_el).unwrap();
        assert_eq!(
            range.GetText(-1).unwrap().to_string(),
            "> ~~~Rust\n> second\n> ~~~"
        );
        let invoke: IInvokeProvider = second_el
            .GetPatternProvider(UIA_InvokePatternId)
            .unwrap()
            .cast()
            .unwrap();
        let dispatch_request = || {
            let mut msg = MSG::default();
            let id = crate::uia::REQUEST;
            assert_ne!(PeekMessageW(&mut msg, hwnd, id, id, PM_REMOVE), 0);
            DispatchMessageW(&msg)
        };
        assert!(set_clipboard(hwnd, "previous"));
        invoke.Invoke().unwrap();
        assert_eq!(clipboard::read(hwnd, true).unwrap(), "previous");
        assert_eq!(dispatch_request(), 1);
        assert_eq!(clipboard::read(hwnd, true).unwrap(), "second\r\n");
        assert_eq!(read(&second_el, UIA_ItemStatusPropertyId), "Copied");
        assert!(set_clipboard(hwnd, "keep this"));
        invoke.Invoke().unwrap();
        SendMessageW(hwnd, WM_CHAR, b'x' as usize, 0);
        assert_eq!(dispatch_request(), 0);
        assert!(invoke.Invoke().is_err());
        assert_eq!(clipboard::read(hwnd, true).unwrap(), "keep this");
        drop(window);
        crate::uia::deliver();
    }
}
