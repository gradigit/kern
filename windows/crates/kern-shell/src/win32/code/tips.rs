//! Register native rectangular tooltip tools only for language tokens
//! that do not fit beside Copy. Use the finished frame's client coordinates.
use super::{with_host, Host};
use crate::BlockPaint;
use std::ptr;
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Controls::{
            TOOLTIPS_CLASSW, TTF_SUBCLASS, TTF_TRANSPARENT, TTM_ADDTOOLW, TTM_DELTOOLW,
            TTM_SETMAXTIPWIDTH, TTS_NOPREFIX, TTTOOLINFOW,
        },
        WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, IsWindow, SendMessageW, CW_USEDEFAULT, WS_EX_TOPMOST,
            WS_POPUP,
        },
    },
};

#[derive(PartialEq, Eq)]
struct Tool {
    bounds: [i32; 4],
    text: Vec<u16>,
}

fn clipped(host: &Host) -> Vec<Tool> {
    let mut tools = Vec::new();
    let Some((_, frame)) = &host.buffer.frame else {
        return tools;
    };
    if frame.overlay.is_some() {
        return tools;
    }
    for line in &frame.lines {
        for marker in &line.markers {
            let BlockPaint::CodeHeader { copy, language, .. } = marker else {
                continue;
            };
            if language.is_empty() {
                continue;
            }
            let pad = (copy.height.round() as i32 / 3).max(2);
            let left = line.x.round() as i32;
            let remaining = copy.x.round() as i32 - left - 3 * pad;
            let font = host.app.state().metrics().base().base().inner().gdi_font();
            if remaining > pad && font.ui_width(language) <= remaining as f32 {
                continue;
            }
            tools.push(Tool {
                bounds: [
                    left,
                    copy.y.round() as i32,
                    copy.right().round() as i32,
                    copy.bottom().round() as i32,
                ],
                text: crate::win32::wide(language),
            });
        }
    }
    tools
}

pub(in crate::win32) struct Window {
    handle: HWND,
    tools: Vec<Tool>,
}

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: this thread owns the control. Destroy it before freeing
        // any tool strings that the control might still reference.
        unsafe {
            if IsWindow(self.handle) != 0 {
                DestroyWindow(self.handle);
            }
        }
    }
}

impl Window {
    unsafe fn new(hwnd: HWND) -> Option<Self> {
        let handle = CreateWindowExW(
            WS_EX_TOPMOST,
            TOOLTIPS_CLASSW,
            ptr::null(),
            WS_POPUP | TTS_NOPREFIX,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            hwnd,
            ptr::null_mut(),
            GetModuleHandleW(ptr::null()),
            ptr::null(),
        );
        (!handle.is_null()).then_some(Self {
            handle,
            tools: Vec::new(),
        })
    }

    unsafe fn replace(&mut self, hwnd: HWND, tools: Vec<Tool>, dpi: u32) -> bool {
        let mut info = TTTOOLINFOW {
            // TTTOOLINFOW_V2_SIZE works with both the unmanifested
            // common controls in test hosts and the application's v6.
            cbSize: std::mem::offset_of!(TTTOOLINFOW, lpReserved) as u32,
            hwnd,
            uFlags: TTF_SUBCLASS | TTF_TRANSPARENT,
            ..Default::default()
        };
        for i in 0..self.tools.len() {
            info.uId = i + 1;
            SendMessageW(
                self.handle,
                TTM_DELTOOLW,
                0,
                std::ptr::addr_of!(info) as isize,
            );
        }
        self.tools = tools;
        SendMessageW(
            self.handle,
            TTM_SETMAXTIPWIDTH,
            0,
            (600 * dpi / 96) as isize,
        );
        for (i, t) in self.tools.iter_mut().enumerate() {
            info.uId = i + 1;
            let [left, top, right, bottom] = t.bounds;
            info.rect = RECT {
                left,
                top,
                right,
                bottom,
            };
            info.lpszText = t.text.as_mut_ptr();
            let added = SendMessageW(
                self.handle,
                TTM_ADDTOOLW,
                0,
                std::ptr::addr_of!(info) as isize,
            );
            if added == 0 {
                // Retire the failed control. A later paint may retry.
                return false;
            }
        }
        true
    }

    #[cfg(test)]
    pub(in crate::win32) fn registered(&self) -> Vec<String> {
        use windows_sys::Win32::UI::Controls::TTM_GETTOOLCOUNT;
        // SAFETY: this control lives on the native test thread.
        let count = unsafe { SendMessageW(self.handle, TTM_GETTOOLCOUNT, 0, 0) };
        assert_eq!(count as usize, self.tools.len());
        self.tools
            .iter()
            .map(|t| String::from_utf16_lossy(&t.text[..t.text.len() - 1]))
            .collect()
    }
}

/// Creating a tooltip and attaching it to the editor can re-enter the window
/// procedure. No Host reference may be live across these calls.
pub(in crate::win32) unsafe fn sync(hwnd: HWND) {
    let Some(Some((existing, tools, dpi))) = with_host(hwnd, |host| {
        let tools = clipped(host);
        if host.tips.as_ref().map_or(&[][..], |t| t.tools.as_slice()) == tools {
            return None;
        }
        Some((host.tips.take(), tools, host.app.dpi()))
    }) else {
        return;
    };
    let Some(mut window) = existing.or_else(|| Window::new(hwnd)) else {
        return;
    };
    if !window.replace(hwnd, tools, dpi) {
        return;
    }
    let previous = with_host(hwnd, |host| host.tips.replace(window));
    drop(previous);
}
