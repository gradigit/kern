//! Windows can cover modal dialogs with its own shutdown screen. Give it
//! a reason while any tab has unsaved changes, and answer the query without
//! changing focus, opening a dialog, or entering the document close path.
use super::*;
use windows_sys::Win32::System::Shutdown::{ShutdownBlockReasonCreate, ShutdownBlockReasonDestroy};

const REASON: &str = "Kern has unsaved changes. Cancel shutdown to review them.";

unsafe fn register(window: HWND) -> bool {
    ShutdownBlockReasonCreate(window, wide(REASON).as_ptr()) != 0
}

pub(super) unsafe fn clear(window: HWND) {
    if with_frame(window, |f| f.shutdown_reason) == Some(true)
        && ShutdownBlockReasonDestroy(window) != 0
    {
        with_frame(window, |f| f.shutdown_reason = false);
    }
}

/// The title changes when crossing a save point, not on each keystroke.
/// Moving a tab refreshes both frames. Always consult the actual documents
/// on a query, even if registering a reason previously failed.
pub(super) unsafe fn refresh(window: HWND) -> bool {
    let dirty = documents(window)
        .into_iter()
        .any(|editor| with_host(editor, |h| h.app.is_dirty()) != Some(false));
    if !dirty {
        clear(window);
    } else if with_frame(window, |f| f.shutdown_reason) == Some(false) && register(window) {
        with_frame(window, |f| f.shutdown_reason = true);
    }
    dirty
}

/// Only reached for a confirmed end of session. Finish a pending zoom
/// preference without opening error UI or writing to any document.
pub(super) unsafe fn finish(window: HWND) {
    clear(window);
    for editor in documents(window) {
        if let Some(config) = typography::drop_pending(editor) {
            if let Some(path) = config_path() {
                let _ = config.save(&path);
            }
        }
    }
}

#[cfg(test)]
#[test]
#[ignore = "creates a private Windows frame and checks its shutdown reason"]
fn reason_on_window_thread() {
    use windows_sys::Win32::System::Shutdown::ShutdownBlockReasonQuery;

    // SAFETY: one hidden window on this test thread. We never request a
    // real end of session. Only its owner may query the registered reason.
    unsafe {
        let class = wide("KernShutdownReasonFrame");
        let instance = GetModuleHandleW(ptr::null());
        let descriptor = WNDCLASSW {
            hInstance: instance,
            lpfnWndProc: Some(frame_proc),
            lpszClassName: class.as_ptr(),
            ..Default::default()
        };
        assert_ne!(RegisterClassW(&descriptor), 0);
        let window = CreateWindowExW(
            0,
            class.as_ptr(),
            ptr::null(),
            WS_OVERLAPPEDWINDOW,
            0,
            0,
            320,
            240,
            ptr::null_mut(),
            ptr::null_mut(),
            instance,
            ptr::null(),
        );
        assert!(!window.is_null());
        assert!(register(window));
        with_frame(window, |f| f.shutdown_reason = true).unwrap();
        let reason = || {
            let mut buf = [0u16; 256];
            let mut len = buf.len() as u32;
            if ShutdownBlockReasonQuery(window, buf.as_mut_ptr(), &mut len) == 0 {
                String::new()
            } else {
                String::from_utf16_lossy(&buf[..buf.iter().position(|u| *u == 0).unwrap()])
            }
        };
        assert_eq!(reason(), REASON);
        assert!(!refresh(window));
        assert_eq!(reason(), "");
        assert_eq!(with_frame(window, |f| f.shutdown_reason), Some(false));
        assert_ne!(DestroyWindow(window), 0);
        assert_ne!(
            windows_sys::Win32::UI::WindowsAndMessaging::UnregisterClassW(class.as_ptr(), instance),
            0
        );
    }
}
