//! Windows clipboard handoff. Snapshot foreign formats before running a
//! converter, then release the clipboard before entering Rich Edit or the
//! document. Only a full transfer authorizes deleting the cut selection.
use super::rtf;
use crate::encoding::clipboard as unicode;
use crate::Event;
#[cfg(test)]
use isolated::{
    close as CloseClipboard, empty as EmptyClipboard, get as GetClipboardData,
    open as OpenClipboard, sequence as GetClipboardSequenceNumber, set as SetClipboardData,
};
use std::ptr;
use std::sync::OnceLock;
#[cfg(not(test))]
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber, OpenClipboard,
    SetClipboardData,
};
use windows_sys::Win32::{
    Foundation::{GlobalFree, HGLOBAL, HWND},
    System::{
        DataExchange::RegisterClipboardFormatW,
        Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE, GMEM_ZEROINIT},
        Ole::CF_UNICODETEXT,
    },
};

const UNICODE: u32 = CF_UNICODETEXT as u32;

struct Formats {
    kern: u32,
    rtf: u32,
    html: u32,
}
fn formats() -> &'static Formats {
    static FORMATS: OnceLock<Formats> = OnceLock::new();
    // SAFETY: static, NUL-terminated format names. Zero is unavailable.
    FORMATS.get_or_init(|| unsafe {
        Formats {
            kern: RegisterClipboardFormatW(windows_sys::w!("com.gradigit.kern.markdown")),
            rtf: RegisterClipboardFormatW(windows_sys::w!("Rich Text Format")),
            html: RegisterClipboardFormatW(windows_sys::w!("HTML Format")),
        }
    })
}

struct Clipboard;
impl Clipboard {
    fn open(hwnd: HWND) -> Option<Self> {
        for _ in 0..5 {
            // SAFETY: the owner window is live on this thread.
            if unsafe { OpenClipboard(hwnd) } != 0 {
                return Some(Self);
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        None
    }

    fn read<T>(&self, format: u32, copy: impl FnOnce(&[u8]) -> T) -> Option<T> {
        if format == 0 {
            return None;
        }
        // SAFETY: the clipboard and global memory stay locked until we
        // have copied the returned data. No foreign pointer escapes.
        unsafe {
            let handle = GetClipboardData(format);
            if handle.is_null() {
                return None;
            }
            let n = GlobalSize(handle);
            if n == 0 || n > isize::MAX as usize {
                return None;
            }
            let ptr = GlobalLock(handle);
            if ptr.is_null() {
                return None;
            }
            let data = copy(std::slice::from_raw_parts(ptr.cast::<u8>(), n));
            GlobalUnlock(handle);
            Some(data)
        }
    }

    fn plain(&self) -> Option<String> {
        self.read(UNICODE, |bytes| {
            // SAFETY: GlobalLock returns storage aligned for u16. Truncate
            // a possible odd tail and bound the search for the terminator.
            let units = unsafe {
                std::slice::from_raw_parts(bytes.as_ptr().cast::<u16>(), bytes.len() / 2)
            };
            unicode::read(units)
        })
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        // SAFETY: balances the successful OpenClipboard on this thread.
        unsafe {
            CloseClipboard();
        }
    }
}

#[cfg(test)]
pub(super) fn read(hwnd: HWND, plain: bool) -> Option<String> {
    match paste(hwnd, plain) {
        Event::Clipboard(value) => value,
        Event::ClipboardMarkdown(value, _) => Some(value),
        _ => unreachable!(),
    }
}

pub(super) fn paste(hwnd: HWND, plain: bool) -> Event {
    let Some(clip) = Clipboard::open(hwnd) else {
        return Event::Clipboard(None);
    };
    if plain {
        return Event::Clipboard(clip.plain());
    }
    let formats = formats();
    if let Some(markdown) = clip
        .read(formats.kern, |bytes| {
            let end = memchr::memchr(0, bytes).unwrap_or(bytes.len());
            let data = &bytes[..end];
            std::str::from_utf8(data)
                .ok()
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        })
        .flatten()
    {
        // SAFETY: read the serial while the clipboard is still open.
        return Event::ClipboardMarkdown(markdown, unsafe { GetClipboardSequenceNumber() });
    }
    let rtf = clip.read(formats.rtf, <[u8]>::to_vec);
    let html = clip.read(formats.html, <[u8]>::to_vec);
    let fallback = clip.plain();
    drop(clip);
    Event::Clipboard(
        rtf.as_deref()
            .and_then(rtf::convert)
            .or_else(|| html.as_deref().and_then(crate::clipboard::from_html))
            .or(fallback),
    )
}

/// Locally owned until a successful SetClipboardData.
struct Block(HGLOBAL);

impl Block {
    fn filled(size: usize, fill: impl FnOnce(*mut u8)) -> Option<Self> {
        if size == 0 || size > isize::MAX as usize {
            return None;
        }
        // SAFETY: allocate movable, zero-initialized storage owned by this
        // value. Only private writers with a checked size can fill a block.
        unsafe {
            let handle = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, size);
            if handle.is_null() {
                return None;
            }
            let block = Self(handle);
            let p = GlobalLock(handle);
            if p.is_null() {
                return None;
            }
            fill(p.cast());
            GlobalUnlock(handle);
            Some(block)
        }
    }

    fn unicode(text: &str) -> Option<Self> {
        let len = unicode::size(text)?;
        Self::filled(len.checked_mul(2)?, |p| {
            // SAFETY: filled allocated len aligned u16 units, including
            // one extra CR per LF and the trailing zero.
            let out = unsafe { std::slice::from_raw_parts_mut(p.cast::<u16>(), len) };
            unicode::write(text, out);
        })
    }

    fn bytes(data: &[u8]) -> Option<Self> {
        Self::filled(data.len().checked_add(1)?, |p| {
            // SAFETY: separate allocations. The extra byte remains NUL.
            unsafe {
                ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
            }
        })
    }

    fn transfer(mut self, _guard: &Clipboard, format: u32) -> bool {
        // SAFETY: the clipboard is open and this is movable global memory.
        if format == 0 || unsafe { SetClipboardData(format, self.0) }.is_null() {
            return false;
        }
        self.0 = ptr::null_mut();
        true
    }
}

impl Drop for Block {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: a failed transfer leaves this block in our ownership.
            unsafe {
                GlobalFree(self.0);
            }
        }
    }
}

pub(super) enum Content {
    Plain,
    Markdown,
}

pub(super) fn put(hwnd: HWND, text: &str, content: Content) -> bool {
    let markdown = match content {
        Content::Plain => None,
        Content::Markdown => Some(text),
    };
    publish(hwnd, text, markdown, None).is_some()
}

pub(super) fn put_fragment(hwnd: HWND, text: &str, markdown: &str, html: &[u8]) -> Option<u32> {
    publish(hwnd, text, Some(markdown), Some(html))
}

fn publish(hwnd: HWND, text: &str, markdown: Option<&str>, html: Option<&[u8]>) -> Option<u32> {
    let unicode = Block::unicode(text)?;
    let custom = |kind: u32, data: &[u8]| {
        if kind == 0 || data.is_empty() || memchr::memchr(0, data).is_some() {
            return None;
        }
        Some((kind, Block::bytes(data)?))
    };
    let kern = match markdown {
        Some(s) => Some(custom(formats().kern, s.as_bytes())?),
        None => None,
    };
    let rich = match html {
        Some(s) => Some(custom(formats().html, s)?),
        None => None,
    };
    let clip = Clipboard::open(hwnd)?;
    // SAFETY: all payloads are ready. Transfer in preference order, still
    // offering Unicode after a failed rich write but withholding the cut.
    if unsafe { EmptyClipboard() } == 0 {
        return None;
    }
    let mut ok = true;
    for (kind, block) in [kern, rich].into_iter().flatten() {
        ok &= block.transfer(&clip, kind);
    }
    ok &= unicode.transfer(&clip, UNICODE);
    // SAFETY: no delayed rendering. No other writer can intervene here.
    ok.then(|| unsafe { GetClipboardSequenceNumber() })
}

pub(super) fn set_clipboard(hwnd: HWND, text: &str) -> bool {
    put(hwnd, text, Content::Plain)
}

#[cfg(test)]
pub(super) fn test_formats(hwnd: HWND, text: &str, rtf: &[u8], html: &[u8], markdown: &[u8]) {
    let clip = Clipboard::open(hwnd).unwrap();
    // SAFETY: the test clipboard is open on the calling thread.
    assert_ne!(unsafe { EmptyClipboard() }, 0);
    let formats = formats();
    for (kind, bytes) in [
        (formats.kern, markdown),
        (formats.rtf, rtf),
        (formats.html, html),
    ] {
        if !bytes.is_empty() {
            assert!(Block::bytes(bytes).unwrap().transfer(&clip, kind));
        }
    }
    assert!(Block::unicode(text).unwrap().transfer(&clip, UNICODE));
}

#[cfg(test)]
pub(super) fn html_fragment(hwnd: HWND) -> String {
    let clip = Clipboard::open(hwnd).unwrap();
    clip.read(formats().html, |b| {
        let n = memchr::memchr(0, b).unwrap_or(b.len());
        String::from_utf8(b[..n].to_vec()).unwrap()
    })
    .unwrap()
}

#[cfg(test)]
#[test]
fn incomplete_fragment_transfers_never_acknowledge_a_cut() {
    let hwnd = ptr::null_mut();
    let text = "the selection";
    let markdown = "**the selection**";
    let html = b"<strong>the selection</strong>";
    assert!(set_clipboard(hwnd, "previous"));
    assert!(put_fragment(hwnd, text, "broken\0tail", html).is_none());
    assert_eq!(read(hwnd, false).as_deref(), Some("previous"));
    for format in [formats().kern, formats().html, UNICODE] {
        isolated::FAIL.set(format);
        assert_eq!(put_fragment(hwnd, text, markdown, html), None);
        assert_eq!(isolated::FAIL.get(), 0);
    }
    let serial = put_fragment(hwnd, text, markdown, html).unwrap();
    assert_eq!(
        paste(hwnd, false),
        Event::ClipboardMarkdown(markdown.to_string(), serial)
    );
    assert_eq!(read(hwnd, true).unwrap(), text);
    assert_eq!(html_fragment(hwnd).as_bytes(), html);
}

/// Only the Windows ownership calls are substituted. Format registration,
/// movable storage, locking, encoding, conversions and commands stay real.
#[cfg(test)]
mod isolated {
    use super::*;
    use std::{
        cell::{Cell, RefCell},
        collections::HashMap,
    };

    thread_local! {
        static OPEN: Cell<bool> = const { Cell::new(false) };
        static SEQUENCE: Cell<u32> = const { Cell::new(1) };
        pub(super) static FAIL: Cell<u32> = const { Cell::new(0) };
        static ITEMS: RefCell<HashMap<u32, Block>> = RefCell::default();
    }

    pub(super) unsafe fn open(_: HWND) -> i32 {
        i32::from(!OPEN.replace(true))
    }
    pub(super) unsafe fn close() -> i32 {
        i32::from(OPEN.replace(false))
    }
    pub(super) unsafe fn sequence() -> u32 {
        SEQUENCE.get()
    }
    pub(super) unsafe fn empty() -> i32 {
        assert!(OPEN.get());
        SEQUENCE.set(SEQUENCE.get().wrapping_add(1));
        ITEMS.with_borrow_mut(|items| items.clear());
        1
    }
    pub(super) unsafe fn get(kind: u32) -> HGLOBAL {
        assert!(OPEN.get());
        ITEMS.with_borrow(|items| items.get(&kind).map_or(ptr::null_mut(), |b| b.0))
    }
    pub(super) unsafe fn set(kind: u32, data: HGLOBAL) -> HGLOBAL {
        assert!(OPEN.get());
        if FAIL.get() == kind {
            FAIL.set(0);
            return ptr::null_mut();
        }
        SEQUENCE.set(SEQUENCE.get().wrapping_add(1));
        ITEMS.with_borrow_mut(|items| items.insert(kind, Block(data)));
        data
    }
}
