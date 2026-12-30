//! End-to-end transfer with unmodified Windows clipboard ownership and
//! sequencing. Run this single-test binary on Windows with --ignored.
#![cfg(windows)]

#[path = "windows_clipboard/station.rs"]
mod station;
use station::{check, send, Editor, Station};
use std::{
    fs, ptr, thread,
    time::{Duration, Instant},
};
use windows_sys::{
    w,
    Win32::{
        System::{
            DataExchange::{
                CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber,
                OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
            },
            Memory::{
                GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE, GMEM_ZEROINIT,
            },
            Ole::CF_UNICODETEXT,
        },
        UI::WindowsAndMessaging::{GetDlgItem, WM_CHAR, WM_KEYDOWN},
    },
};

const UNICODE: u32 = CF_UNICODETEXT as u32;
const SAVE: usize = 103;
const UNDO: usize = 201;
const CUT: usize = 203;
const COPY: usize = 204;
const MARKDOWN: usize = 205;
const PASTE: usize = 206;
const SELECT_ALL: usize = 207;
const PLAIN: usize = 214;

struct Clip<'a>(&'a Station);
impl<'a> Clip<'a> {
    fn open(station: &'a Station) -> Self {
        station.verify();
        // SAFETY: only the new station, with our own private owner.
        check(unsafe { OpenClipboard(station.owner) } != 0);
        Self(station)
    }

    fn set(&self, format: u32, bytes: &[u8]) {
        // SAFETY: the extra two bytes terminate either UTF-16 or UTF-8.
        unsafe {
            let h = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, bytes.len() + 2);
            check(!h.is_null());
            let data = GlobalLock(h);
            check(!data.is_null());
            ptr::copy_nonoverlapping(bytes.as_ptr(), data.cast(), bytes.len());
            GlobalUnlock(h);
            if SetClipboardData(format, h).is_null() {
                windows_sys::Win32::Foundation::GlobalFree(h);
                panic!("clipboard rejected format {format}");
            }
        }
    }

    fn write(&self, text: &str, formats: &[(u32, &[u8])]) {
        // SAFETY: open for the lifetime of this guard.
        check(unsafe { EmptyClipboard() } != 0);
        for &(format, bytes) in formats {
            self.set(format, bytes);
        }
        self.set(
            UNICODE,
            &text
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>(),
        );
    }

    fn read(&self, format: u32) -> String {
        // SAFETY: read only within the HGLOBAL and copy before unlocking.
        let data = unsafe {
            let h = GetClipboardData(format);
            assert!(!h.is_null(), "format {format} missing");
            let data = GlobalLock(h);
            check(!data.is_null());
            let bytes = std::slice::from_raw_parts(data.cast::<u8>(), GlobalSize(h)).to_vec();
            GlobalUnlock(h);
            bytes
        };
        if format == UNICODE {
            let wide: Vec<_> = data
                .chunks_exact(2)
                .map(|b| u16::from_le_bytes([b[0], b[1]]))
                .collect();
            String::from_utf16(&wide[..wide.iter().position(|u| *u == 0).unwrap()]).unwrap()
        } else {
            String::from_utf8(data[..data.iter().position(|b| *b == 0).unwrap()].to_vec()).unwrap()
        }
    }
    fn sequence(&self) -> u32 {
        self.0.verify();
        // SAFETY: assigned to the private station with the clipboard open.
        unsafe { GetClipboardSequenceNumber() }
    }
}

impl Drop for Clip<'_> {
    fn drop(&mut self) {
        // SAFETY: balances OpenClipboard on this thread.
        unsafe {
            CloseClipboard();
        }
    }
}

fn document(app: &Editor, expected: &str) {
    app.menu(SAVE);
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        let saved = fs::read_to_string(&app.path).unwrap();
        if saved == expected {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "unexpected save ({} bytes, expected {}): {:?}",
            saved.len(),
            expected.len(),
            saved.chars().take(64).collect::<String>()
        );
        thread::sleep(Duration::from_millis(15));
    }
}

fn select(app: &Editor, needle: &str) {
    app.menu(208); // native Find bar
                   // SAFETY: obtain the edit control of this editor only.
    let query = unsafe { GetDlgItem(app.editor(), 1001) };
    for u in needle.encode_utf16() {
        send(query, WM_CHAR, u as usize);
    }
    send(query, WM_KEYDOWN, 13);
    send(query, WM_KEYDOWN, 27);
}

fn fragment(html: &str) -> &str {
    let field = |s: &str| {
        html.lines()
            .find_map(|line| line.strip_prefix(s))
            .unwrap()
            .trim()
            .parse::<usize>()
            .unwrap()
    };
    let start = field("StartFragment:");
    let end = field("EndFragment:");
    assert!(html[..start].ends_with("<!--StartFragment-->"));
    assert!(html[end..].starts_with("<!--EndFragment-->"));
    &html[start..end]
}

#[test]
#[ignore = "creates a private station and starts two native Windows editors"]
fn transfer_between_native_editors() {
    let station = Station::new();
    let clipboard = || Clip::open(&station);
    // SAFETY: static, terminated format names after switching station.
    let (kern, html, rtf) = unsafe {
        (
            RegisterClipboardFormatW(w!("com.gradigit.kern.markdown")),
            RegisterClipboardFormatW(w!("HTML Format")),
            RegisterClipboardFormatW(w!("Rich Text Format")),
        )
    };
    assert_ne!(kern, 0);
    assert_ne!(html, 0);
    assert_ne!(rtf, 0);
    let original = "A **bold 한🙂** line\n\nLast";
    let from = station.launch("from.md", original);
    let to = station.launch("to.md", "");
    clipboard().write("keep", &[]);
    from.menu(COPY);
    assert_eq!(clipboard().read(UNICODE), "keep");
    from.menu(SELECT_ALL);
    from.menu(COPY);
    assert_eq!(clipboard().read(UNICODE), original.replace('\n', "\r\n"));
    assert_eq!(clipboard().read(kern), original);
    from.menu(MARKDOWN);
    assert_eq!(clipboard().read(kern), original);

    // Keep a clipboard lock across a Cut. A failed transfer must not
    // delete the selection or alter the clipboard's sequence number.
    {
        let locked = clipboard();
        let before = locked.sequence();
        from.menu(CUT);
        assert_eq!(locked.sequence(), before);
    }
    document(&from, original);
    from.send(WM_KEYDOWN, 0x24); // Home collapses the selection.
    select(&from, "bold 한🙂");
    from.menu(COPY);
    assert_eq!(clipboard().read(UNICODE), "bold 한🙂");
    assert_eq!(clipboard().read(kern), "**bold 한🙂**");
    let markup = clipboard().read(html);
    assert!(fragment(&markup).contains("bold 한🙂"), "{markup}");

    to.menu(PASTE);
    document(&to, "**bold 한🙂**");
    to.menu(UNDO);
    document(&to, "");
    to.menu(PLAIN);
    document(&to, "bold 한🙂");
    to.menu(UNDO);
    document(&to, "");
    from.menu(CUT);
    assert_eq!(clipboard().read(kern), "**bold 한🙂**");
    from.menu(PASTE);
    document(&from, original);
    from.menu(UNDO);
    from.menu(UNDO);
    document(&from, original);
    from.close();

    let rtf_text = br"{\rtf1\ansi {\b Rich} text}";
    for (formats, expected) in [
        (
            vec![(html, markup.as_bytes()), (rtf, rtf_text.as_slice())],
            "**Rich** text",
        ),
        (vec![(html, markup.as_bytes())], "**bold 한🙂**"),
        (
            vec![(rtf, b"invalid".as_slice()), (html, b"\xff".as_slice())],
            "plain\ntext",
        ),
    ] {
        clipboard().write("plain\r\ntext", &formats);
        to.menu(PASTE);
        document(&to, expected);
        to.menu(UNDO);
        document(&to, "");
        to.menu(PLAIN);
        document(&to, "plain\ntext");
        to.menu(UNDO);
        document(&to, "");
    }
    let large = "one 한🙂\r\ntwo\rthree\n".repeat(4000);
    clipboard().write(&large, &[]);
    to.menu(PASTE);
    document(&to, &large.replace("\r\n", "\n").replace('\r', "\n"));
    to.menu(UNDO);
    document(&to, "");
    to.close();
}
