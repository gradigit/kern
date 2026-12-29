//! Import RTF with Windows Rich Edit and its Text Object Model. Stream
//! already-owned bytes into a private control, then visit formatting runs.
//! The control has no clipboard access, editor focus or OLE host callback.
use crate::clipboard::{monospace, Attributes, Markdown};
use std::{ptr, sync::OnceLock};
use windows::core::Interface;
use windows::Win32::UI::Controls::RichEdit::{
    tomCharFormat, tomExtend, tomTrue, IRichEditOle, ITextDocument, ITextRange2, EDITSTREAM,
    EM_EXLIMITTEXT, EM_GETOLEINTERFACE, EM_STREAMIN, MSFTEDIT_CLASS, SF_RTF,
};
use windows_sys::Win32::{
    Foundation::HWND,
    System::LibraryLoader::{LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32},
    UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, SendMessageW, ES_MULTILINE, HWND_MESSAGE, WS_CHILD,
    },
};

struct RichEdit(HWND);

impl Drop for RichEdit {
    fn drop(&mut self) {
        // SAFETY: owned, private child on the creating thread.
        unsafe {
            DestroyWindow(self.0);
        }
    }
}

impl RichEdit {
    fn create() -> Option<Self> {
        static LOADED: OnceLock<bool> = OnceLock::new();
        // SAFETY: load the system component once for this process. Its
        // class registration has to outlive every control created with it.
        if !*LOADED.get_or_init(|| unsafe {
            !LoadLibraryExW(
                windows_sys::w!("msftedit.dll"),
                ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
            .is_null()
        }) {
            return None;
        }
        // SAFETY: a system window class, message-only parent, no user data.
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                MSFTEDIT_CLASS.0,
                ptr::null(),
                WS_CHILD | ES_MULTILINE as u32,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
            )
        };
        (!hwnd.is_null()).then_some(Self(hwnd))
    }

    fn load(&self, mut bytes: &[u8]) -> Option<ITextDocument> {
        let mut stream = EDITSTREAM {
            dwCookie: std::ptr::addr_of_mut!(bytes) as usize,
            dwError: 0,
            pfnCallback: Some(read),
        };
        // SAFETY: synchronous calls. The callback can only borrow bytes
        // while this stack frame and the source buffer are live.
        unsafe {
            SendMessageW(self.0, EM_EXLIMITTEXT, 0, i32::MAX as isize);
            SendMessageW(
                self.0,
                EM_STREAMIN,
                SF_RTF as usize,
                std::ptr::addr_of_mut!(stream) as isize,
            );
            if stream.dwError != 0 {
                return None;
            }
            let mut ole: *mut std::ffi::c_void = ptr::null_mut();
            SendMessageW(
                self.0,
                EM_GETOLEINTERFACE,
                0,
                std::ptr::addr_of_mut!(ole) as isize,
            );
            if ole.is_null() {
                return None;
            }
            // EM_GETOLEINTERFACE transfers one reference to the caller.
            IRichEditOle::from_raw(ole).cast().ok()
        }
    }
}

unsafe extern "system" fn read(cookie: usize, dest: *mut u8, count: i32, written: *mut i32) -> u32 {
    if written.is_null() || count < 0 || cookie == 0 {
        return 1;
    }
    // SAFETY: EM_STREAMIN supplies a writable count-byte buffer and out
    // parameter. The cookie is the unique slice cursor in RichEdit::load.
    unsafe {
        let rest = &mut *(cookie as *mut &[u8]);
        let n = rest.len().min(count as usize);
        *written = 0;
        if n > 0 {
            if dest.is_null() {
                return 1;
            }
            ptr::copy_nonoverlapping(rest.as_ptr(), dest, n);
            *rest = &rest[n..];
            *written = n as i32;
        }
    }
    0
}

pub(super) fn convert(bytes: &[u8]) -> Option<String> {
    if !bytes.starts_with(br"{\rtf") {
        return None;
    }
    let control = RichEdit::create()?;
    let doc = control.load(bytes)?;
    let mut markdown = Markdown::default();
    // SAFETY: every TOM object has a live reference and is used on the
    // control thread before the private control is destroyed.
    unsafe {
        let range = doc.Range(0, 0).ok()?;
        // Each story ends in a synthetic paragraph mark.
        let limit = range.GetStoryLength().ok()?.saturating_sub(1);
        let mut at = 0;
        while at < limit {
            range.SetRange(at, at).ok()?;
            range.EndOf(tomCharFormat.0, tomExtend.0).ok()?;
            let end = range.GetEnd().ok()?.min(limit);
            if end <= at {
                return None;
            }
            range.SetRange(at, end).ok()?;
            at = end;
            let font = range.GetFont().ok()?;
            if font.GetHidden().ok() == Some(tomTrue.0) {
                continue;
            }
            let raw = range.GetText().ok()?.to_string();
            if raw.is_empty() {
                continue;
            }
            // GetURL expands the supplied range to the enclosing link,
            // including its hidden target. Only a duplicate may move.
            let link = range
                .GetDuplicate()
                .ok()
                .and_then(|r| r.cast::<ITextRange2>().ok())
                .and_then(|r| r.GetURL().ok())
                .map(|url| url.to_string())
                .filter(|s| !s.is_empty())
                .map(|s| s.trim().trim_matches('"').into());
            let attrs = Attributes {
                bold: font.GetBold().ok() == Some(tomTrue.0),
                italic: font.GetItalic().ok() == Some(tomTrue.0),
                mono: font
                    .GetName()
                    .is_ok_and(|name| monospace(&name.to_string())),
                strike: font.GetStrikeThrough().ok() == Some(tomTrue.0),
                link,
            };
            if raw.contains(['\r', '\x0b']) {
                markdown.text(
                    &attrs,
                    &raw.replace("\r\n", "\n").replace(['\r', '\x0b'], "\n"),
                );
            } else {
                markdown.text(&attrs, &raw);
            }
        }
    }
    markdown.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_rich_edit_imports_semantic_inline_runs_without_a_clipboard() {
        use windows::Win32::System::Com::{
            CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED,
        };
        // SAFETY: the test owns this apartment and balances it at scope exit.
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
        }
        struct Apartment;
        impl Drop for Apartment {
            fn drop(&mut self) {
                unsafe { CoUninitialize() }
            }
        }
        let _com = Apartment;
        assert!(convert(b"plain text").is_none());
        for (rtf,expected) in [
            (br"{\rtf1\ansi Normal {\b Bold words} {\i italic} {\strike gone}!}".as_slice(),"Normal **Bold words** *italic* ~~gone~~!"),
            (br#"{\rtf1\ansi {\b Bold} {\i Italic} {\field{\*\fldinst HYPERLINK "https://example.com/docs"}{\fldrslt Link}}}"#,"**Bold** *Italic* [Link](https://example.com/docs)"),
            (br"{\rtf1\ansi\uc1 \u-10916?\par \u-10179?\u-8638?}","한\n🙂"),
            (br"{\rtf1\ansi{\fonttbl{\f0 Arial;}{\f1 Consolas;}}\f0 Text {\f1 a_b}}","Text `a_b`"),
        ]{
            assert_eq!(convert(rtf).as_deref(),Some(expected),"{:?}",String::from_utf8_lossy(rtf));
        }
    }
}
