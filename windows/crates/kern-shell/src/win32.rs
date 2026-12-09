//! The Win32 host: window class, message loop, message translation and
//! double-buffered GDI painting.
//!
//! This module is deliberately thin. It owns no editing policy: every message
//! becomes an [`Event`] for the platform-neutral [`App`], and every [`Effect`]
//! is executed here (repaint, title, save, error, discard confirmation, quit).
//! The VK -> key table and the `WM_*` map are the only untestable part of the
//! shell, so they stay small and dumb.

use std::path::{Path, PathBuf};
use std::ptr;

use kern_view::{keymap, Key, KeyEvent, Modifiers, TextMetrics};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateSolidBrush, DeleteDC,
    DeleteObject, EndPaint, FillRect, InvalidateRect, SelectObject, UpdateWindow, HDC, PAINTSTRUCT,
    SRCCOPY,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::Dialogs::{
    CommDlgExtendedError, GetOpenFileNameW, GetSaveFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST,
    OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows_sys::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, VK_A, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME,
    VK_LEFT, VK_MENU, VK_NEXT, VK_O, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_S, VK_SHIFT, VK_TAB, VK_UP,
    VK_Y, VK_Z,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW,
    GetWindowLongPtrW, IsWindow, LoadCursorW, MessageBoxW, PostQuitMessage, RegisterClassW,
    SetWindowLongPtrW, SetWindowTextW, ShowWindow, TranslateMessage, CS_HREDRAW, CS_VREDRAW,
    CW_USEDEFAULT, GWLP_USERDATA, IDC_IBEAM, IDNO, IDYES, MB_ICONERROR, MB_ICONWARNING, MB_OK,
    MB_YESNO, MB_YESNOCANCEL, MSG, SIZE_MINIMIZED, SW_SHOW, WHEEL_DELTA, WM_CHAR, WM_CLOSE,
    WM_CREATE, WM_DESTROY, WM_ENTERSIZEMOVE, WM_ERASEBKGND, WM_EXITSIZEMOVE, WM_KEYDOWN,
    WM_KILLFOCUS, WM_MOUSEWHEEL, WM_PAINT, WM_QUERYENDSESSION, WM_SIZE, WM_SYSKEYDOWN, WNDCLASSW,
    WS_OVERLAPPEDWINDOW,
};

use crate::app::{shell_shortcut, App, CloseChoice, Discard, Effect, Event};
use crate::file::write_atomic;
use crate::gdi::{wide, GdiFont, GdiMetrics, GdiPainter, Theme};
use crate::paint::Painter;

/// Everything the window procedure owns.
struct Host {
    app: App<GdiMetrics>,
    font: GdiFont,
    theme: Theme,
    /// High surrogate of an astral character split across two `WM_CHAR`s.
    surrogate: Option<u16>,
    /// Inside a modal resize/move loop: resizes are coalesced until it ends.
    in_size_move: bool,
    /// Latest size seen during the loop.
    pending_resize: Option<(f32, f32)>,
}

/// Entry point of the Windows binary: create the window and run the loop.
pub fn run() {
    let path: Option<PathBuf> = std::env::args_os().nth(1).map(PathBuf::from);
    // SAFETY: this is the process entry point; every handle is checked and
    // the window procedure owns everything created here.
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let instance = GetModuleHandleW(ptr::null());
        let class_name = wide("KernShellWindow");
        let cursor = LoadCursorW(ptr::null_mut(), IDC_IBEAM);
        let window_class = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: ptr::null_mut(),
            hCursor: cursor,
            hbrBackground: ptr::null_mut(),
            lpszMenuName: ptr::null(),
            lpszClassName: class_name.as_ptr(),
        };
        if RegisterClassW(&window_class) == 0 {
            message_box(ptr::null_mut(), "Kern could not register its window class.");
            return;
        }
        let title = wide("Kern");
        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            900,
            700,
            ptr::null_mut(),
            ptr::null_mut(),
            instance,
            ptr::null(),
        );
        if hwnd.is_null() {
            message_box(ptr::null_mut(), "Kern could not create its window.");
            return;
        }
        ShowWindow(hwnd, SW_SHOW);
        UpdateWindow(hwnd);
        // Open after the window is visible so an error box has a parent.
        if let Some(path) = path {
            dispatch(hwnd, Event::Open(path));
        }
        let mut message: MSG = MSG::default();
        while GetMessageW(&mut message, ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

/// The window procedure: one arm per message, everything else default.
///
/// # Safety
///
/// Called by Windows with a valid `hwnd` and message arguments.
unsafe extern "system" fn wndproc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_CREATE => {
            if create_host(hwnd) {
                0
            } else {
                -1
            }
        }
        WM_SIZE => {
            let width = (lparam & 0xFFFF) as u16 as f32;
            let height = ((lparam >> 16) & 0xFFFF) as u16 as f32;
            let event = with_host(hwnd, |host| {
                if wparam == SIZE_MINIMIZED as usize {
                    return None;
                }
                if host.in_size_move {
                    // Coalesce: one rewrap when the drag ends, not one per pixel.
                    host.pending_resize = Some((width, height));
                    None
                } else {
                    Some(Event::Resize { width, height })
                }
            });
            if let Some(Some(event)) = event {
                dispatch(hwnd, event);
            }
            0
        }
        WM_ENTERSIZEMOVE => {
            with_host(hwnd, |host| host.in_size_move = true);
            0
        }
        WM_EXITSIZEMOVE => {
            let pending = with_host(hwnd, |host| {
                host.in_size_move = false;
                host.pending_resize.take()
            });
            if let Some(Some((width, height))) = pending {
                dispatch(hwnd, Event::Resize { width, height });
            }
            0
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let modifiers = modifiers();
            // Letters only reach the keymap as Ctrl shortcuts (without Alt);
            // plain letters must arrive as WM_CHAR text or they insert twice.
            if let Some(key) = key_from_vk(wparam as u16, modifiers.ctrl && !modifiers.alt) {
                let event = KeyEvent { key, modifiers };
                if shell_shortcut(event).is_some() || keymap(event).is_some() {
                    dispatch(hwnd, Event::Key(event));
                    return 0;
                }
            }
            DefWindowProcW(hwnd, message, wparam, lparam)
        }
        WM_CHAR => {
            let unit = wparam as u16;
            let ch = with_host(hwnd, |host| {
                if (0xD800..0xDC00).contains(&unit) {
                    host.surrogate = Some(unit);
                    return None;
                }
                if (0xDC00..0xE000).contains(&unit) {
                    let high = host.surrogate.take()?;
                    let code =
                        0x1_0000 + ((u32::from(high) - 0xD800) << 10) + (u32::from(unit) - 0xDC00);
                    return char::from_u32(code);
                }
                host.surrogate = None;
                char::from_u32(u32::from(unit))
            });
            if let Some(Some(ch)) = ch {
                // One text policy: the keymap sees the character with the
                // modifiers and rejects control chars, Ctrl chords and Alt.
                let event = KeyEvent {
                    key: Key::Char(ch),
                    modifiers: modifiers(),
                };
                dispatch(hwnd, Event::Key(event));
            }
            0
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam >> 16) & 0xFFFF) as u16 as i16 as f32;
            let effects = with_host(hwnd, |host| {
                let line_height = host.app.state().metrics().line_height();
                // Wheel forward (positive) scrolls up: a negative pixel delta.
                let pixels = -delta / WHEEL_DELTA as f32 * 3.0 * line_height;
                host.app.handle(Event::Wheel(pixels))
            });
            if let Some(effects) = effects {
                apply_effects(hwnd, effects);
            }
            0
        }
        WM_KILLFOCUS => {
            with_host(hwnd, |host| host.app.state_mut().seal_history());
            0
        }
        WM_QUERYENDSESSION => {
            // Windows is shutting down or logging off: protect unsaved work
            // with the same prompt as WM_CLOSE. 1 allows the session to end,
            // 0 vetoes it.
            let dirty = with_host(hwnd, |host| host.app.is_dirty()).unwrap_or(false);
            if !dirty {
                1
            } else {
                match confirm_close(hwnd) {
                    CloseChoice::Save => {
                        // The host writes synchronously; a failed or cancelled
                        // save leaves the document dirty and vetoes shutdown.
                        dispatch(hwnd, Event::Save);
                        if with_host(hwnd, |host| host.app.is_dirty()).unwrap_or(false) {
                            0
                        } else {
                            1
                        }
                    }
                    CloseChoice::Discard => 1,
                    CloseChoice::Cancel => 0,
                }
            }
        }
        WM_PAINT => {
            let mut paint: PAINTSTRUCT = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut paint);
            if !dc.is_null() {
                with_host(hwnd, |host| paint_frame(hwnd, dc, host));
                EndPaint(hwnd, &paint);
            }
            0
        }
        WM_ERASEBKGND => 1,
        WM_CLOSE => {
            // Ask the app: it closes the window (`Effect::Close`) or asks
            // save/discard/cancel first (`Effect::ConfirmClose`).
            dispatch(hwnd, Event::Close);
            0
        }
        WM_DESTROY => {
            let pointer = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Host;
            if !pointer.is_null() {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Box::from_raw(pointer));
            }
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}

/// Draw one frame into the paint DC through a double buffer.
///
/// The buffer is the whole client area, not the paint plan: during a coalesced
/// resize the plan still describes the old size, and the strip a growing window
/// exposed must be filled (the window class never erases its background).
///
/// # Safety
///
/// `hwnd` must be a live window and `dc` a live paint device context.
unsafe fn paint_frame(hwnd: HWND, dc: HDC, host: &mut Host) {
    let plan = host.app.paint_plan();
    let mut client = RECT::default();
    GetClientRect(hwnd, &mut client);
    let width = (client.right - client.left).max(1);
    let height = (client.bottom - client.top).max(1);
    // Draw the whole frame into a memory DC, then blit it once, so a line
    // never flickers.
    let memory = CreateCompatibleDC(dc);
    if memory.is_null() {
        return;
    }
    let bitmap = CreateCompatibleBitmap(dc, width, height);
    if bitmap.is_null() {
        DeleteDC(memory);
        return;
    }
    let previous = SelectObject(memory, bitmap);
    if previous.is_null() {
        DeleteObject(bitmap);
        DeleteDC(memory);
        return;
    }
    // Background first: the plan may cover less than the client during a drag.
    let background = CreateSolidBrush(host.theme.background);
    let full = RECT {
        left: 0,
        top: 0,
        right: width,
        bottom: height,
    };
    FillRect(memory, &full, background);
    DeleteObject(background);
    GdiPainter::new(memory, &host.font, &host.theme).paint(&plan);
    BitBlt(dc, 0, 0, width, height, memory, 0, 0, SRCCOPY);
    SelectObject(memory, previous);
    DeleteObject(bitmap);
    DeleteDC(memory);
}

/// Create the app and its font and attach them to the window.
///
/// # Safety
///
/// `hwnd` must be a live window.
unsafe fn create_host(hwnd: HWND) -> bool {
    let Some(font) = GdiFont::new(hwnd) else {
        return false;
    };
    let metrics = font.metrics();
    let mut client = windows_sys::Win32::Foundation::RECT::default();
    GetClientRect(hwnd, &mut client);
    let width = (client.right - client.left) as f32;
    let height = (client.bottom - client.top) as f32;
    let app = App::new(metrics, width.max(1.0), height.max(1.0));
    let title = wide(&app.title());
    let host = Box::new(Host {
        app,
        font,
        theme: Theme::default(),
        surrogate: None,
        in_size_move: false,
        pending_resize: None,
    });
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(host) as isize);
    SetWindowTextW(hwnd, title.as_ptr());
    true
}

/// Run `f` on the host attached to `hwnd` and return its result.
///
/// The borrow is confined to the call: nothing can escape it.
///
/// # Safety
///
/// `hwnd` must be a live window whose user data is a `Host` pointer (or null).
unsafe fn with_host<T>(hwnd: HWND, f: impl FnOnce(&mut Host) -> T) -> Option<T> {
    let pointer = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Host;
    if pointer.is_null() {
        None
    } else {
        Some(f(&mut *pointer))
    }
}

/// Send one event to the app and execute its effects.
///
/// # Safety
///
/// `hwnd` must be a live window.
unsafe fn dispatch(hwnd: HWND, event: Event) {
    let effects = match with_host(hwnd, |host| host.app.handle(event)) {
        Some(effects) => effects,
        None => return,
    };
    apply_effects(hwnd, effects);
}

/// Execute the effects of one event.
///
/// Rule: no borrow of the host is held across an effect that pumps messages
/// (file dialogs, message boxes). Each arm takes what it needs from the host
/// first, then runs the blocking call.
///
/// # Safety
///
/// `hwnd` must be a live window.
unsafe fn apply_effects(hwnd: HWND, effects: Vec<Effect>) {
    for effect in effects {
        // An effect may destroy the window (`Close`), and a recursive dispatch
        // can do it before this loop resumes: never apply an effect to a dead
        // window.
        if IsWindow(hwnd) == 0 {
            return;
        }
        match effect {
            Effect::Repaint => {
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            Effect::SetTitle(title) => {
                let title = wide(&title);
                SetWindowTextW(hwnd, title.as_ptr());
            }
            Effect::Save(path) => {
                let text = match with_host(hwnd, |host| host.app.text()) {
                    Some(text) => text,
                    None => return,
                };
                match write_atomic(&path, &text) {
                    Ok(()) => dispatch(hwnd, Event::Saved),
                    Err(error) => {
                        dispatch(
                            hwnd,
                            Event::SaveFailed(format!(
                                "Could not save {}: {error}",
                                path.display()
                            )),
                        );
                    }
                }
            }
            Effect::OpenDialog => match open_file_dialog(hwnd) {
                Ok(path) => dispatch(hwnd, Event::OpenPath(path)),
                Err(message) => {
                    // A failed dialog is not a cancel: report it, then leave
                    // the app unchanged as a cancel would.
                    message_box(hwnd, &message);
                    dispatch(hwnd, Event::OpenPath(None));
                }
            },
            Effect::SaveAsDialog => {
                let current =
                    with_host(hwnd, |host| host.app.path().map(Path::to_path_buf)).flatten();
                match save_file_dialog(hwnd, current.as_deref()) {
                    Ok(path) => dispatch(hwnd, Event::SaveAsPath(path)),
                    Err(message) => {
                        message_box(hwnd, &message);
                        dispatch(hwnd, Event::SaveAsPath(None));
                    }
                }
            }
            Effect::ShowError(message) => message_box(hwnd, &message),
            Effect::ConfirmDiscard(discard) => match discard {
                Discard::Open(path) => {
                    let message = format!(
                        "This document has unsaved changes.\n\nDiscard them and open {}?",
                        path.display()
                    );
                    if confirm(hwnd, &message) {
                        dispatch(hwnd, Event::OpenDiscarding(path));
                    }
                }
            },
            Effect::ConfirmClose => {
                let choice = confirm_close(hwnd);
                dispatch(hwnd, Event::CloseConfirmed(choice));
            }
            Effect::Close => {
                DestroyWindow(hwnd);
            }
        }
    }
}

/// Show a modal error box.
///
/// # Safety
///
/// `hwnd` must be a live window or null.
unsafe fn message_box(hwnd: HWND, message: &str) {
    let message = wide(message);
    let caption = wide("Kern");
    MessageBoxW(
        hwnd,
        message.as_ptr(),
        caption.as_ptr(),
        MB_OK | MB_ICONERROR,
    );
}

/// Ask a yes/no question; `true` for yes.
///
/// # Safety
///
/// `hwnd` must be a live window or null.
unsafe fn confirm(hwnd: HWND, message: &str) -> bool {
    let message = wide(message);
    let caption = wide("Kern");
    MessageBoxW(
        hwnd,
        message.as_ptr(),
        caption.as_ptr(),
        MB_YESNO | MB_ICONWARNING,
    ) == IDYES
}

/// Ask save/discard/cancel before closing.
///
/// # Safety
///
/// `hwnd` must be a live window or null.
unsafe fn confirm_close(hwnd: HWND) -> CloseChoice {
    let message = wide("This document has unsaved changes.\n\nSave before closing?");
    let caption = wide("Kern");
    match MessageBoxW(
        hwnd,
        message.as_ptr(),
        caption.as_ptr(),
        MB_YESNOCANCEL | MB_ICONWARNING,
    ) {
        IDYES => CloseChoice::Save,
        IDNO => CloseChoice::Discard,
        // Cancel - and any dialog failure - keeps the window open.
        _ => CloseChoice::Cancel,
    }
}

/// Capacity of the file dialog buffer, in UTF-16 units: room for long paths.
const DIALOG_BUFFER: usize = 32768;

/// The common-dialog filter: Markdown first, then every file.
fn file_filter() -> Vec<u16> {
    // Double NUL terminated: `wide` supplies the final NUL after the last
    // entry's own terminator.
    wide("Markdown (*.md;*.markdown)\0*.md;*.markdown\0All files (*.*)\0*.*\0")
}

/// Put `path` at the start of a dialog buffer (truncated to fit).
fn fill_buffer(buffer: &mut [u16], path: Option<&Path>) {
    use std::os::windows::ffi::OsStrExt;

    let Some(path) = path else {
        return;
    };
    let mut units: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .take(buffer.len() - 1)
        .collect();
    // A cut inside a surrogate pair would make an ill-formed path.
    if units
        .last()
        .is_some_and(|unit| (0xD800..0xDC00).contains(unit))
    {
        units.pop();
    }
    buffer[..units.len()].copy_from_slice(&units);
}

/// The path in a dialog buffer: up to the first NUL, `None` when empty.
fn path_from_buffer(buffer: &[u16]) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;

    let len = buffer.iter().position(|unit| *unit == 0)?;
    if len == 0 {
        return None;
    }
    Some(PathBuf::from(std::ffi::OsString::from_wide(&buffer[..len])))
}

/// Run the open dialog; `Some` is the chosen path, `Ok(None)` a user cancel.
///
/// # Safety
///
/// `hwnd` must be a live window or null.
unsafe fn open_file_dialog(hwnd: HWND) -> Result<Option<PathBuf>, String> {
    let mut buffer = [0u16; DIALOG_BUFFER];
    let filter = file_filter();
    let title = wide("Open");
    let mut dialog = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFilter: filter.as_ptr(),
        lpstrFile: buffer.as_mut_ptr(),
        nMaxFile: buffer.len() as u32,
        lpstrTitle: title.as_ptr(),
        Flags: OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..OPENFILENAMEW::default()
    };
    if GetOpenFileNameW(&mut dialog) != 0 {
        Ok(path_from_buffer(&buffer))
    } else {
        dialog_result()
    }
}

/// Run the save-as dialog, prefilled with the current file; `Some` is the
/// chosen path, `Ok(None)` a user cancel.
///
/// # Safety
///
/// `hwnd` must be a live window or null.
unsafe fn save_file_dialog(hwnd: HWND, current: Option<&Path>) -> Result<Option<PathBuf>, String> {
    let mut buffer = [0u16; DIALOG_BUFFER];
    fill_buffer(&mut buffer, current);
    let filter = file_filter();
    let title = wide("Save As");
    let extension = wide("md");
    let mut dialog = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFilter: filter.as_ptr(),
        lpstrFile: buffer.as_mut_ptr(),
        nMaxFile: buffer.len() as u32,
        lpstrTitle: title.as_ptr(),
        lpstrDefExt: extension.as_ptr(),
        Flags: OFN_EXPLORER | OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..OPENFILENAMEW::default()
    };
    if GetSaveFileNameW(&mut dialog) != 0 {
        Ok(path_from_buffer(&buffer))
    } else {
        dialog_result()
    }
}

/// Classify a common dialog's 0 return: a real cancel or a dialog failure.
///
/// `CommDlgExtendedError` is 0 for a cancel and a `CDERR_*`/`FNERR_*` code for
/// a failure (out of memory, invalid owner, buffer too small, bad template).
fn dialog_result() -> Result<Option<PathBuf>, String> {
    // SAFETY: plain query of this thread's last common-dialog error.
    let code = unsafe { CommDlgExtendedError() };
    if code == 0 {
        Ok(None)
    } else {
        Err(format!("The file dialog failed (error {code:#x})."))
    }
}

/// The modifier state of the current message.
fn modifiers() -> Modifiers {
    // SAFETY: GetKeyState is a plain query of this thread's input state.
    unsafe {
        Modifiers {
            shift: GetKeyState(VK_SHIFT as i32) < 0,
            ctrl: GetKeyState(VK_CONTROL as i32) < 0,
            alt: GetKeyState(VK_MENU as i32) < 0,
        }
    }
}

/// Translate a virtual-key code into a [`Key`], when it is a key the keymap can
/// decide without the character message.
///
/// Letters are only translated when `shortcut` (Ctrl without Alt): a plain
/// letter must reach `WM_CHAR` as text, or it would insert twice.
fn key_from_vk(vk: u16, shortcut: bool) -> Option<Key> {
    Some(match vk {
        VK_LEFT => Key::Left,
        VK_RIGHT => Key::Right,
        VK_UP => Key::Up,
        VK_DOWN => Key::Down,
        VK_HOME => Key::Home,
        VK_END => Key::End,
        VK_PRIOR => Key::PageUp,
        VK_NEXT => Key::PageDown,
        VK_BACK => Key::Backspace,
        VK_DELETE => Key::Delete,
        VK_RETURN => Key::Enter,
        VK_TAB => Key::Tab,
        VK_ESCAPE => Key::Escape,
        VK_A if shortcut => Key::Char('a'),
        VK_O if shortcut => Key::Char('o'),
        VK_S if shortcut => Key::Char('s'),
        VK_Y if shortcut => Key::Char('y'),
        VK_Z if shortcut => Key::Char('z'),
        _ => return None,
    })
}
