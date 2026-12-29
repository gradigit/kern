//! The test build stores real movable global memory in a thread-local
//! clipboard. Exercise the editor command path without changing user data.
use super::*;

#[test]
#[ignore = "uses a native editor window and Rich Edit"]
fn private_clipboard_and_editor_roundtrip() {
    // SAFETY: a dedicated STA owns the window and balances its COM apartment.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
        let window = Window::new("KernClipboardTestWindow");
        let h = window.0;
        with_host(h, |host| host.app.enable_desktop()).unwrap();
        let editor = || with_host(h, |host| host.app.text()).unwrap();
        let menu = |id| {
            SendMessageW(h, WM_COMMAND, id, 0);
        };
        let pasted = || clipboard::read(h, false).unwrap().replace("\r\n", "\n");

        let rtf = br"{\rtf1\ansi {\b Rich} text}";
        let html = "<em>HTML 한🙂</em>".as_bytes();
        clipboard::test_formats(h, "plain", rtf, html, b"# Kern");
        assert_eq!(pasted(), "# Kern");
        clipboard::test_formats(h, "plain", rtf, html, b"");
        menu(206);
        assert_eq!(editor(), "**Rich** text");
        menu(201);
        assert_eq!(editor(), "");
        menu(214);
        assert_eq!(editor(), "plain");
        menu(201);
        clipboard::test_formats(h, "plain", b"invalid RTF", html, b"");
        menu(206);
        assert_eq!(editor(), "*HTML 한🙂*");
        menu(201);
        clipboard::test_formats(h, "plain", b"", b"\xff", b"");
        assert_eq!(pasted(), "plain");
        let raw = "# Heading\n\n- [ ] task";
        dispatch(h, Event::Text(raw.into()));
        menu(207);
        menu(204);
        assert_eq!(pasted(), raw);
        assert_eq!(
            clipboard::read(h, true).unwrap(),
            "# Heading\r\n\r\n- [ ] task"
        );
        assert!(!clipboard::set_clipboard(h, "prefix\0suffix"));
        assert_eq!(pasted(), raw);
        let rich = "A **bold 한🙂** line";
        dispatch(h, Event::Text(rich.into()));
        let start = rich.find("bold").unwrap();
        let end = rich.rfind("**").unwrap();
        dispatch(
            h,
            Event::Accessible(crate::AccessibleAction::Select(start..end)),
        );
        menu(204);
        assert_eq!(clipboard::read(h, true).unwrap(), "bold 한🙂");
        assert_eq!(pasted(), "**bold 한🙂**");
        menu(203);
        assert!(editor().len() < rich.len());
        menu(201);
        assert_eq!(editor(), rich);
        drop(window);
        windows::Win32::System::Com::CoUninitialize();
    }
}
