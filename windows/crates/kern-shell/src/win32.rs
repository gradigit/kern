//! The Win32 host: window class, message loop, message translation and
//! double-buffered GDI painting.
//!
//! This module is deliberately thin. It owns no editing policy: every message
//! becomes an [`Event`] for the platform-neutral [`App`], and every [`Effect`]
//! is executed here (repaint, title, save, error, discard confirmation, quit).
//! The VK -> key table and the `WM_*` map are the only untestable part of the
//! shell, so they stay small and dumb.

use std::path::PathBuf;
use std::ptr;

use kern_view::{keymap, Key, KeyEvent, Modifiers, TextMetrics};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject,
    EndPaint, InvalidateRect, SelectObject, UpdateWindow, PAINTSTRUCT, SRCCOPY,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, VK_A, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME,
    VK_LEFT, VK_MENU, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_S, VK_SHIFT, VK_TAB, VK_UP, VK_Y,
    VK_Z,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW,
    GetWindowLongPtrW, LoadCursorW, MessageBoxW, PostQuitMessage, RegisterClassW,
    SetWindowLongPtrW, SetWindowTextW, ShowWindow, TranslateMessage, CS_HREDRAW, CS_VREDRAW,
    CW_USEDEFAULT, GWLP_USERDATA, IDC_IBEAM, IDYES, MB_ICONERROR, MB_ICONWARNING, MB_OK, MB_YESNO,
    MSG, SIZE_MINIMIZED, SW_SHOW, WHEEL_DELTA, WM_CHAR, WM_CLOSE, WM_CREATE, WM_DESTROY,
    WM_ENTERSIZEMOVE, WM_ERASEBKGND, WM_EXITSIZEMOVE, WM_KEYDOWN, WM_KILLFOCUS, WM_MOUSEWHEEL,
    WM_PAINT, WM_SIZE, WM_SYSKEYDOWN, WNDCLASSW, WS_OVERLAPPEDWINDOW,
};

use crate::app::{is_shell_shortcut, App, Discard, Effect, Event};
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
                if is_shell_shortcut(event) || keymap(event).is_some() {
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
        WM_PAINT => {
            let mut paint: PAINTSTRUCT = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut paint);
            if !dc.is_null() {
                with_host(hwnd, |host| paint_frame(dc, host));
                EndPaint(hwnd, &paint);
            }
            0
        }
        WM_ERASEBKGND => 1,
        WM_CLOSE => {
            // Ask the app: it destroys the window (Effect::Quit) or asks first.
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
/// # Safety
///
/// `dc` must be a live paint device context.
unsafe fn paint_frame(dc: windows_sys::Win32::Graphics::Gdi::HDC, host: &mut Host) {
    let plan = host.app.paint_plan();
    let width = plan.width.ceil().max(1.0) as i32;
    let height = plan.height.ceil().max(1.0) as i32;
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
/// # Safety
///
/// `hwnd` must be a live window.
unsafe fn apply_effects(hwnd: HWND, effects: Vec<Effect>) {
    for effect in effects {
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
                match std::fs::write(&path, text) {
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
            Effect::ShowError(message) => message_box(hwnd, &message),
            Effect::ConfirmDiscard(discard) => {
                let message = match &discard {
                    Discard::Open(path) => format!(
                        "This document has unsaved changes.\n\nDiscard them and open {}?",
                        path.display()
                    ),
                    Discard::Quit => {
                        "This document has unsaved changes.\n\nDiscard them and quit?".to_string()
                    }
                };
                if confirm(hwnd, &message) {
                    match discard {
                        Discard::Open(path) => dispatch(hwnd, Event::OpenDiscarding(path)),
                        Discard::Quit => dispatch(hwnd, Event::Quit),
                    }
                }
            }
            Effect::Quit => {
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
        VK_S if shortcut => Key::Char('s'),
        VK_Y if shortcut => Key::Char('y'),
        VK_Z if shortcut => Key::Char('z'),
        _ => return None,
    })
}
