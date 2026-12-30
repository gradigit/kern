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
        for (before, selection, after, markdown, visible) in [
            (
                "A ",
                "![한🙂](images/hello.png \"title\")",
                " end",
                "![한🙂](images/hello.png \"title\")",
                "\u{fffc}",
            ),
            ("A ", "$x^2$", " end", "$x^2$", "x²"),
            ("# Title ", "부분", "\n\nbody", "**부분**", "부분"),
            ("~~~\nlet ", "value", " = 1;\n~~~\n", "`value`", "value"),
            (
                "A\n\n",
                "```mermaid\nflowchart TD\nA --> B\n```\n",
                "\nend",
                "```mermaid\nflowchart TD\nA --> B\n```\n",
                "\u{fffc}",
            ),
            (
                "A [**b",
                "ol",
                "d**](page \"title\") end",
                "[**ol**](page \"title\")",
                "ol",
            ),
            (
                "A **one ",
                "two** and *three",
                " four* end",
                "**two** and *three*",
                "two and three",
            ),
        ] {
            let raw = format!("{before}{selection}{after}");
            dispatch(
                h,
                Event::Accessible(crate::AccessibleAction::SetValue(raw.clone())),
            );
            let start = before.len();
            let select = || {
                dispatch(
                    h,
                    Event::Accessible(crate::AccessibleAction::Select(
                        start..start + selection.len(),
                    )),
                )
            };
            select();
            menu(204);
            assert_eq!(pasted(), markdown, "{raw}");
            assert_eq!(clipboard::read(h, true).unwrap(), visible, "{raw}");
            assert!(clipboard::html_fragment(h).contains("<!--StartFragment-->"));
            menu(206);
            assert_eq!(editor(), raw, "paste onto the copied selection");
            menu(207);
            menu(206);
            assert_eq!(editor(), markdown, "paste into another paragraph");
            menu(201);
            assert_eq!(editor(), raw);
            menu(207);
            menu(214);
            assert_eq!(editor(), visible, "plain paste");
            menu(201);
            select();
            menu(203);
            let deleted = editor();
            assert_ne!(deleted, raw);
            assert_eq!(pasted(), markdown);
            menu(206);
            assert_eq!(editor(), raw, "paste after cut");
            menu(201);
            assert_eq!(editor(), deleted);
            menu(201);
            assert_eq!(editor(), raw);
        }
        drop(window);
        windows::Win32::System::Com::CoUninitialize();
    }
}
