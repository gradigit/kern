//! The Win32 host: window class, message loop, message translation and
//! double-buffered GDI painting.
//!
//! This module is deliberately thin. It owns no editing policy: every message
//! becomes an [`Event`] for the platform-neutral [`App`], and every [`Effect`]
//! is executed here (repaint, title, save, error, discard confirmation, quit).
//! Private-window tests cover the message translation and native controls
//! without sending keystrokes to the user's desktop.

use std::path::{Path, PathBuf};
use std::ptr;

use kern_view::{keymap, Key, KeyEvent, Modifiers, TextMetrics};

use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject,
    EndPaint, FillRect, InvalidateRect, ScreenToClient, SelectObject, SetBkColor, SetTextColor,
    UpdateWindow, HBITMAP, HDC, HGDIOBJ, PAINTSTRUCT, SRCCOPY,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::Dialogs::{
    CommDlgExtendedError, GetOpenFileNameW, GetSaveFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST,
    OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows_sys::Win32::UI::Controls::SetScrollInfo;
use windows_sys::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::Input::Ime::{
    ImmGetCompositionStringW, ImmGetContext, ImmNotifyIME, ImmReleaseContext,
    ImmSetCandidateWindow, ImmSetCompositionWindow, CANDIDATEFORM, CFS_EXCLUDE, CFS_POINT,
    COMPOSITIONFORM, CPS_CANCEL, GCS_COMPSTR, GCS_RESULTSTR, HIMC, ISC_SHOWUICOMPOSITIONWINDOW,
    NI_COMPOSITIONSTR,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, GetKeyState, ReleaseCapture, SetCapture, SetFocus, VK_A, VK_BACK, VK_CONTROL,
    VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_LEFT, VK_MENU, VK_NEXT, VK_OEM_COMMA,
    VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_TAB, VK_UP, VK_Z,
};
use windows_sys::Win32::UI::Shell::{
    DragAcceptFiles, DragFinish, DragQueryFileW, ShellExecuteW, HDROP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateMenu, CreatePopupMenu, DestroyMenu, SetMenu, MF_POPUP, MF_SEPARATOR,
    MF_STRING, WM_COMMAND, WM_CONTEXTMENU, WM_CTLCOLOREDIT, WM_DROPFILES, WM_INITMENUPOPUP,
    WS_CLIPCHILDREN,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetCursorPos,
    GetMessageW, GetScrollInfo, GetWindowLongPtrW, IsWindow, LoadCursorW, LoadIconW, MessageBoxW,
    PostQuitMessage, RegisterClassW, SetCursor, SetTimer, SetWindowLongPtrW, SetWindowPos,
    SetWindowTextW, ShowWindow, TranslateMessage, CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW,
    CW_USEDEFAULT, GWLP_USERDATA, HTCLIENT, IDC_HAND, IDC_IBEAM, IDNO, IDYES, MB_DEFBUTTON2,
    MB_ICONERROR, MB_ICONWARNING, MB_OK, MB_YESNO, MB_YESNOCANCEL, MSG, SB_BOTTOM, SB_LINEDOWN,
    SB_LINEUP, SB_PAGEDOWN, SB_PAGEUP, SB_THUMBPOSITION, SB_THUMBTRACK, SB_TOP, SB_VERT,
    SCROLLINFO, SIF_DISABLENOSCROLL, SIF_PAGE, SIF_POS, SIF_RANGE, SIF_TRACKPOS, SIZE_MINIMIZED,
    SWP_NOACTIVATE, SWP_NOZORDER, SW_SHOW, SW_SHOWNORMAL, WHEEL_DELTA, WM_CHAR, WM_CLOSE, WM_COPY,
    WM_CREATE, WM_CUT, WM_DESTROY, WM_DPICHANGED, WM_ENTERSIZEMOVE, WM_ERASEBKGND, WM_EXITSIZEMOVE,
    WM_GETOBJECT, WM_IME_CHAR, WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION, WM_IME_SETCONTEXT,
    WM_IME_STARTCOMPOSITION, WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_PASTE,
    WM_QUERYENDSESSION, WM_SETCURSOR, WM_SETFOCUS, WM_SIZE, WM_SYSKEYDOWN, WM_TIMER, WM_VSCROLL,
    WNDCLASSW, WS_OVERLAPPEDWINDOW, WS_VSCROLL,
};

use crate::app::{
    shell_shortcut, App, CompositionEvent, ConfirmChoice, Discard, Effect, Event, MouseEvent,
    MouseKind, ScrollBarEvent, ScrollMetrics,
};
use crate::config::{config_path, Config};
use crate::file::write_atomic_bytes;
use crate::gdi::{wide, GdiBrushes, GdiFont, GdiPainter};
use crate::image::ImageStore;
use crate::ime::{ImeMessage, ImeState, ImeTransition};
use crate::latency::setup_from_env;
use crate::paint::{PaintPlan, Painter, Redraw};
use crate::theme::Palette;
use crate::PlatformMetrics;

use clipboard::set_clipboard;
mod about;
mod appearance;
mod caret;
mod clipboard;
mod code;
mod context;
mod drag;
mod export;
mod find;
mod frame;
mod links;
mod preferences;
mod present;
mod quick_open;
mod rtf;
mod spelling;
mod typography;

/// Everything the window procedure owns.
struct Host {
    /// The app measures through a cache: a caret query or repaint of an
    /// unchanged line reuses its shaped runs and per-char advances. The font
    /// the painter draws with is the one inside these metrics - one family
    /// for measuring and painting, replaced only by `set_metrics`.
    app: App<PlatformMetrics>,
    spelling: spelling::Session,
    code: code::Hover,
    caret: caret::State,
    tips: Option<code::tips::Window>,
    pending_menu: Option<context::Pending>,
    headings: crate::outline::sidebar::HeadingIndex,
    find_fields: Option<find::Fields>,
    updating_find: bool,
    /// The image store shared by the app's paint plan and its layout metrics:
    /// one decode serves both, so a widget reserves exactly the pixels that
    /// are painted.
    images: ImageStore,
    /// The colors the app's frames resolve from.
    palette: Palette,
    /// Solid brushes reused across paints.
    brushes: GdiBrushes,
    /// The double buffer, kept across paints and recreated only on resize.
    buffer: BackBuffer,
    /// DirectWrite's paint target for the buffer, kept across paints and
    /// recreated only on resize (or dropped when the backend falls back).
    text_target: Option<crate::dwrite_com::DwriteTarget>,
    /// A small reusable band for runs clipped to a horizontal table viewport.
    table_target: Option<crate::dwrite_com::DwriteTarget>,
    /// The IME message state: which character messages are IME echoes.
    ime: ImeState,
    /// High surrogate of an astral character split across two `WM_CHAR`s.
    surrogate: Option<u16>,
    /// Inside a modal resize/move loop: resizes are coalesced until it ends.
    in_size_move: bool,
    wheel_remainder: i32,
    pending_zoom: Option<Config>,
    /// Latest size seen during the loop.
    pending_resize: Option<(f32, f32)>,
    /// Time and client point of a potential triple click's second press.
    last_double: Option<(std::time::Instant, f32, f32)>,
    drag_scroll: Option<(f32, f32)>,
    /// The UI Automation bridge: empty (and free) until a client asks for the
    /// provider, then kept current after every event.
    #[cfg(feature = "uia")]
    a11y: crate::uia::A11yHost,
}

/// The icon resource id, matching `#define IDI_KERN` in `windows/kern.rc`.
const IDI_KERN: usize = 101;

/// Entry point of the Windows binary: create the window and run the loop.
pub fn run() {
    // The release binary is a GUI-subsystem executable with no console: a
    // panic must be recorded and shown instead of vanishing with the process.
    // The hook runs this callback on a joined helper thread, so the modal
    // box's message loop never re-enters `wndproc` while a `&mut Host` is live.
    crate::panic_hook::install_panic_hook(crate::panic_hook::panic_log_path(), |summary| {
        // SAFETY: a null owner window is allowed for a process-wide box, and
        // `wide` returns NUL-terminated buffers that live until the call.
        unsafe {
            let text = wide(summary);
            let caption = wide("Kern - fatal error");
            MessageBoxW(
                ptr::null_mut(),
                text.as_ptr(),
                caption.as_ptr(),
                MB_OK | MB_ICONERROR,
            );
        }
    });
    let paths = std::env::args_os().skip(1).map(PathBuf::from);
    // SAFETY: this is the process entry point; every handle is checked and
    // the window procedure owns everything created here.
    unsafe {
        // DirectWrite is COM: initialize the UI thread once, before any
        // factory is created. A failure is not fatal - the text backend falls
        // back to GDI when DirectWrite cannot initialize.
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        frame::run(paths);
        export::collect(ptr::null_mut(), true);
        #[cfg(feature = "uia")]
        crate::uia::shutdown();
        if com.is_ok() {
            windows::Win32::System::Com::CoUninitialize();
        }
    }
}

/// The window owns the menu after SetMenu succeeds. A partial tree must
/// be destroyed on failure, including any popup not attached yet.
unsafe fn install_menu(hwnd: HWND) {
    let bar = CreateMenu();
    if bar.is_null() {
        return;
    }
    for (name, items) in crate::menu::MENUS {
        let popup = CreatePopupMenu();
        if popup.is_null() {
            DestroyMenu(bar);
            return;
        }
        if AppendMenuW(bar, MF_POPUP, popup as usize, wide(name).as_ptr()) == 0 {
            DestroyMenu(popup);
            DestroyMenu(bar);
            return;
        }
        for item in *items {
            if AppendMenuW(popup, MF_STRING, item.id, wide(&item.label()).as_ptr()) == 0 {
                DestroyMenu(bar);
                return;
            }
            if item.id == 104
                && AppendMenuW(
                    popup,
                    MF_STRING,
                    crate::menu::EXPORT,
                    wide("Export &Markdown...").as_ptr(),
                ) == 0
            {
                DestroyMenu(bar);
                return;
            }
            if item.id == 101 && !frame::strip::add_file_items(popup) {
                DestroyMenu(bar);
                return;
            }
        }
        if *name == "&Edit" && !frame::strip::add_find_items(popup) {
            DestroyMenu(bar);
            return;
        }
        if *name == "&View" && !appearance::add(popup) {
            DestroyMenu(bar);
            return;
        }
        if *name == "&File"
            && (!frame::strip::add_path_items(popup)
                || AppendMenuW(popup, MF_SEPARATOR, 0, ptr::null()) == 0
                || AppendMenuW(popup, MF_STRING, crate::menu::EXIT, wide("E&xit").as_ptr()) == 0)
        {
            DestroyMenu(bar);
            return;
        }
    }
    if !frame::strip::add_window_menu(bar) || !about::add_help_menu(bar) || SetMenu(hwnd, bar) == 0
    {
        DestroyMenu(bar);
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
    const CHECK_FILE_TIMER: usize = 0x4649;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        WM_CANCELMODE, WM_MBUTTONDOWN, WM_RBUTTONDOWN,
    };
    if matches!(
        message,
        WM_KILLFOCUS
            | WM_CANCELMODE
            | WM_KEYDOWN
            | WM_SYSKEYDOWN
            | WM_COMMAND
            | WM_LBUTTONDOWN
            | WM_RBUTTONDOWN
            | WM_MBUTTONDOWN
            | WM_MOUSEWHEEL
            | WM_MOUSEHWHEEL
            | WM_VSCROLL
            | WM_IME_STARTCOMPOSITION
            | WM_SIZE
            | WM_CLOSE
    ) {
        context::cancel(hwnd);
    }
    match message {
        export::READY => {
            export::collect(hwnd, false);
            0
        }
        #[cfg(feature = "uia")]
        crate::uia::REQUEST => {
            use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus;
            use windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
            use windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible;
            use windows_sys::Win32::UI::WindowsAndMessaging::{GetAncestor, PostMessageW, GA_ROOT};
            // SetFocus can send messages to both windows. No host borrow
            // may survive it. Validate the request again before dispatch.
            let enabled =
                || IsWindowEnabled(hwnd) != 0 && IsWindowEnabled(GetAncestor(hwnd, GA_ROOT)) != 0;
            let focus = with_host(hwnd, |h| h.a11y.requests_focus(wparam)) == Some(true);
            if focus && enabled() && IsWindowVisible(hwnd) != 0 && GetFocus() != hwnd {
                SetFocus(hwnd);
            }
            let apply = enabled() && (!focus || GetFocus() == hwnd);
            let Some(request) =
                with_host(hwnd, |host| host.a11y.take(wparam, &host.app, apply)).flatten()
            else {
                return 0;
            };
            dispatch(hwnd, request.event);
            if request.menu {
                // Opening the popup synchronously would block its caller
                // until someone dismisses the menu.
                return PostMessageW(hwnd, WM_CONTEXTMENU, hwnd as usize, -1) as isize;
            }
            1
        }
        FIND_READY => {
            dispatch(hwnd, Event::FindReady);
            0
        }
        IMAGES_READY => {
            dispatch(hwnd, Event::ImagesReady);
            0
        }
        spelling::READY | windows_sys::Win32::UI::WindowsAndMessaging::WM_INPUTLANGCHANGE => {
            present::request(hwnd);
            if message == spelling::READY {
                0
            } else {
                DefWindowProcW(hwnd, message, wparam, lparam)
            }
        }
        spelling::MENU_READY => {
            context::resume(hwnd, false);
            0
        }
        WM_TIMER if wparam == context::TIMER => {
            context::resume(hwnd, true);
            0
        }
        WM_TIMER if matches!(wparam, code::LEAVE | code::FEEDBACK) => {
            code::tick(hwnd, wparam);
            0
        }
        WM_TIMER if wparam == caret::TIMER => {
            caret::timer(hwnd);
            0
        }
        WM_TIMER if wparam == spelling::TIMER => {
            with_host(hwnd, |host| host.spelling.submit(hwnd, &host.app));
            0
        }
        WM_TIMER if wparam == drag::TIMER => {
            drag::tick(hwnd);
            0
        }
        WM_TIMER if wparam == typography::ZOOM_TIMER => {
            typography::flush_zoom(hwnd);
            0
        }
        WM_TIMER if wparam == CHECK_FILE_TIMER => {
            export::collect(hwnd, false);
            // The window owns its timer. No timer callback holds the host
            // across a modal call and DestroyWindow retires the timer.
            if !frame::closing(hwnd)
                && with_host(hwnd, |host| {
                    !host.in_size_move && host.app.needs_file_tick()
                })
                .unwrap_or(false)
            {
                dispatch(hwnd, Event::FileTick);
            }
            0
        }
        WM_CREATE => {
            if create_host(hwnd) {
                SetTimer(hwnd, CHECK_FILE_TIMER, 900, None);
                0
            } else {
                -1
            }
        }
        WM_CONTEXTMENU if wparam == hwnd as usize => {
            context::show(hwnd, lparam);
            0
        }
        WM_INITMENUPOPUP if lparam >> 16 == 0 => {
            context::refresh(hwnd, wparam as _);
            appearance::state(hwnd, wparam as _);
            0
        }
        WM_COMMAND if lparam == 0 && wparam == crate::menu::EXPORT => {
            dispatch(hwnd, Event::ExportRequested);
            0
        }
        WM_COMMAND if lparam == 0 && wparam == crate::menu::EXIT => {
            dispatch(hwnd, Event::Close);
            0
        }
        WM_COMMAND if lparam == 0 && wparam <= 0xffff => {
            if appearance::command(hwnd, wparam) || find::menu(hwnd, wparam) {
                return 0;
            }
            if let Some(shortcut) = crate::menu::shortcut(wparam) {
                dispatch(hwnd, Event::Key(shortcut));
                return 0;
            }
            DefWindowProcW(hwnd, message, wparam, lparam)
        }
        WM_COMMAND if lparam != 0 => {
            find::notification(hwnd, wparam, lparam as HWND);
            0
        }
        windows_sys::Win32::UI::WindowsAndMessaging::WM_CTLCOLORSTATIC => {
            let dc = wparam as HDC;
            with_host(hwnd, |host| {
                SetTextColor(dc, crate::gdi::colorref(host.palette.text));
                SetBkColor(dc, crate::gdi::colorref(host.palette.find_bar));
                host.brushes.panel() as LRESULT
            })
            .unwrap_or(0)
        }
        WM_CTLCOLOREDIT => {
            let dc = wparam as HDC;
            with_host(hwnd, |host| {
                SetTextColor(dc, crate::gdi::colorref(host.palette.text));
                SetBkColor(dc, crate::gdi::colorref(host.palette.background));
                host.brushes.background() as LRESULT
            })
            .unwrap_or(0)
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
        #[cfg(feature = "uia")]
        windows_sys::Win32::UI::WindowsAndMessaging::WM_MOVE => {
            update_accessible_origin(hwnd);
            0
        }
        WM_GETOBJECT => {
            // A UIA root request (UiaRootObjectId, -25): hand the fragment-root
            // provider to the accessibility core. Any other object id (the
            // MSAA client id, say) keeps the default handling. The provider is
            // created on first request and lives with the host.
            #[cfg(feature = "uia")]
            if lparam as i32 == crate::uia::root_object_id() {
                update_accessible_origin(hwnd);
                let provider = with_host(hwnd, |host| host.a11y.root_provider(&host.app)).flatten();
                if let Some(provider) = provider {
                    // SAFETY: the window is live and the provider is owned for
                    // the call; UIA takes what references it needs.
                    let result =
                        unsafe { crate::uia::return_root(hwnd.cast(), wparam, lparam, &provider) };
                    return result;
                }
            }
            DefWindowProcW(hwnd, message, wparam, lparam)
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let modifiers = modifiers();
            // While the find bar or a modal overlay is open it owns the keys
            // the editor keymap does not bind (Escape, Enter, Tab...), so the
            // app sees them before DefWindowProc would swallow them.
            let modal_open =
                with_host(hwnd, |host| host.app.keyboard_modal_open()).unwrap_or(false);
            // Letters only reach the keymap as Ctrl or Alt chords (never as
            // AltGr, whose text arrives through WM_CHAR); plain letters must
            // arrive as WM_CHAR text or they insert twice.
            if let Some(key) = key_from_vk(wparam as u16, modifiers) {
                let event = KeyEvent { key, modifiers };
                if modal_open || shell_shortcut(event).is_some() || keymap(event).is_some() {
                    dispatch(hwnd, Event::Key(event));
                    return 0;
                }
            }
            DefWindowProcW(hwnd, message, wparam, lparam)
        }
        WM_CHAR => {
            // IME-originated characters arrive through the composition and
            // its commit: the echo after a result string is suppressed by the
            // message state, not by the view's (already cleared) composition.
            if with_host(hwnd, |host| host.ime.handle(ImeMessage::Char))
                == Some(ImeTransition::SuppressChar)
            {
                return 0;
            }
            // A Ctrl or Alt chord is a shortcut, not text. TranslateMessage
            // still posts the character for some chords (Ctrl+, is ','), and
            // dispatching it would run the shortcut a second time. AltGr is
            // Ctrl+Alt together and is text.
            let modifier_state = modifiers();
            if modifier_state.ctrl ^ modifier_state.alt {
                return 0;
            }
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
                    modifiers: modifier_state,
                };
                dispatch(hwnd, Event::Key(event));
            }
            0
        }
        WM_IME_SETCONTEXT => {
            // Kern already paints the underlined preedit. Keep the candidate
            // list under IME control without creating a second text window.
            DefWindowProcW(
                hwnd,
                message,
                wparam,
                lparam & !(ISC_SHOWUICOMPOSITIONWINDOW as isize),
            )
        }
        WM_IME_STARTCOMPOSITION => {
            with_host(hwnd, |host| host.ime.handle(ImeMessage::StartComposition));
            if with_host(hwnd, |host| host.app.settings_sheet().is_some()).unwrap_or(false) {
                // The settings sheet is the only non-text overlay.
                cancel_ime_composition(hwnd);
            } else {
                dispatch(hwnd, Event::Composition(CompositionEvent::Start));
                position_composition_window(hwnd);
            }
            0
        }
        WM_IME_COMPOSITION => {
            let flags = lparam as u32;
            if flags == 0 {
                // Explicit cancellation, even if no END message follows.
                with_host(hwnd, |host| host.ime.handle(ImeMessage::EndComposition));
                dispatch(hwnd, Event::Composition(CompositionEvent::Cancel));
                return 0;
            }
            let transition = with_host(hwnd, |host| {
                host.ime.handle(ImeMessage::Composition {
                    update: flags & GCS_COMPSTR != 0,
                    commit: flags & GCS_RESULTSTR != 0,
                })
            });
            if with_host(hwnd, |host| host.app.settings_sheet().is_some()).unwrap_or(false) {
                cancel_ime_composition(hwnd);
                return 0;
            }
            if let Some(action) = transition {
                // Read both strings before a dispatch can re-enter the host.
                let result = if matches!(
                    action,
                    ImeTransition::Commit | ImeTransition::CommitAndUpdate
                ) {
                    ime_composition_string(hwnd, GCS_RESULTSTR)
                } else {
                    None
                };
                let update = if matches!(
                    action,
                    ImeTransition::Update | ImeTransition::CommitAndUpdate
                ) {
                    ime_composition_string(hwnd, GCS_COMPSTR)
                } else {
                    None
                };
                deliver_composition(hwnd, result, update);
            }
            position_composition_window(hwnd);
            0
        }
        WM_IME_ENDCOMPOSITION => {
            // A composition that ends without a result string was cancelled;
            // after a commit this clears an already-empty state. It also ends
            // the character suppression window.
            let transition = with_host(hwnd, |host| host.ime.handle(ImeMessage::EndComposition));
            if transition == Some(ImeTransition::Cancel) {
                dispatch(hwnd, Event::Composition(CompositionEvent::Cancel));
            }
            0
        }
        WM_IME_CHAR => {
            // The IME's text already went through the composition/commit
            // path: never let the default procedure turn this into a second
            // `WM_CHAR`.
            if with_host(hwnd, |host| host.ime.handle(ImeMessage::ImeChar))
                == Some(ImeTransition::SuppressChar)
            {
                0
            } else {
                DefWindowProcW(hwnd, message, wparam, lparam)
            }
        }
        WM_DPICHANGED => {
            // wparam: the new DPI (x in the low word, y in the high word).
            // lparam: the suggested window rectangle at the new scale, owned
            // by the message.
            let dpi = (wparam & 0xFFFF) as u32;
            if dpi == 0 || lparam == 0 {
                return 0;
            }
            let suggested = &*(lparam as *const RECT);
            SetWindowPos(
                hwnd,
                ptr::null_mut(),
                suggested.left,
                suggested.top,
                suggested.right - suggested.left,
                suggested.bottom - suggested.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            change_dpi(hwnd, dpi);
            0
        }
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            let delta = (wparam >> 16) as i16;
            const MK_SHIFT: usize = 4;
            if message == WM_MOUSEHWHEEL || wparam & (MK_SHIFT | 8) == MK_SHIFT {
                let (x, y) = mouse_position(lparam);
                let mut pt = POINT {
                    x: x as i32,
                    y: y as i32,
                };
                if ScreenToClient(hwnd, &mut pt) != 0 {
                    let (x, y) = (pt.x as f32, pt.y as f32);
                    if let Some(height) = with_host(hwnd, |host| {
                        host.app
                            .over_wide_table(x, y)
                            .then(|| host.app.state().metrics().line_height())
                    })
                    .flatten()
                    {
                        let sign = if message == WM_MOUSEHWHEEL { 1. } else { -1. };
                        dispatch(
                            hwnd,
                            Event::PanTable {
                                x,
                                y,
                                delta: sign * f32::from(delta) / WHEEL_DELTA as f32 * 3. * height,
                            },
                        );
                        return 0;
                    }
                }
                if message == WM_MOUSEHWHEEL {
                    return 0;
                }
            }
            const MK_CONTROL: usize = 8;
            if wparam & MK_CONTROL != 0 && !modal_open(hwnd) {
                typography::wheel(hwnd, delta);
            } else if let Some(height) = with_host(hwnd, |host| {
                host.wheel_remainder = 0;
                host.app.state().metrics().line_height()
            }) {
                // Use the full dispatcher to publish scrolled UIA ranges.
                let pixels = -f32::from(delta) / WHEEL_DELTA as f32 * 3.0 * height;
                dispatch(hwnd, Event::Wheel(pixels));
            }
            0
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            drag::stop(hwnd);
            let (x, y) = mouse_position(lparam);
            SetFocus(hwnd);
            code::pointer(hwnd, Some((x, y)));
            SetCapture(hwnd);
            // CS_DBLCLKS replaces the second button-down with DBLCLK. The
            // third press is a normal DOWN, so remember the double click's
            // time and position until the next press.
            let now = std::time::Instant::now();
            let previous = with_host(hwnd, |host| {
                std::mem::replace(
                    &mut host.last_double,
                    (message == WM_LBUTTONDBLCLK).then_some((now, x, y)),
                )
            })
            .flatten();
            let kind = if message == WM_LBUTTONDBLCLK {
                MouseKind::DoubleClick
            } else if previous.is_some_and(|(time, old_x, old_y)| {
                use windows_sys::Win32::UI::{
                    HiDpi::GetSystemMetricsForDpi,
                    Input::KeyboardAndMouse::GetDoubleClickTime,
                    WindowsAndMessaging::{SM_CXDOUBLECLK, SM_CYDOUBLECLK},
                };
                let dpi = GetDpiForWindow(hwnd);
                now.duration_since(time).as_millis() <= u128::from(GetDoubleClickTime())
                    && 2.0 * (x - old_x).abs() <= GetSystemMetricsForDpi(SM_CXDOUBLECLK, dpi) as f32
                    && 2.0 * (y - old_y).abs() <= GetSystemMetricsForDpi(SM_CYDOUBLECLK, dpi) as f32
            }) {
                MouseKind::TripleClick
            } else {
                MouseKind::Down
            };
            dispatch(
                hwnd,
                Event::Mouse(MouseEvent {
                    kind,
                    x,
                    y,
                    modifiers: mouse_modifiers(wparam),
                }),
            );
            0
        }
        windows_sys::Win32::UI::WindowsAndMessaging::WM_CAPTURECHANGED => {
            drag::stop(hwnd);
            with_host(hwnd, |host| host.app.cancel_selection_drag());
            0
        }
        WM_LBUTTONUP => {
            ReleaseCapture();
            let (x, y) = mouse_position(lparam);
            dispatch(
                hwnd,
                Event::Mouse(MouseEvent {
                    kind: MouseKind::Up,
                    x,
                    y,
                    modifiers: mouse_modifiers(wparam),
                }),
            );
            0
        }
        windows_sys::Win32::UI::Controls::WM_MOUSELEAVE => {
            code::pointer(hwnd, None);
            0
        }
        WM_MOUSEMOVE => {
            // Drag only while this window holds the capture a press took.
            if GetCapture() != hwnd {
                code::pointer(hwnd, Some(mouse_position(lparam)));
                return DefWindowProcW(hwnd, message, wparam, lparam);
            }
            let (x, y) = mouse_position(lparam);
            drag::moved(hwnd, x, y);
            0
        }
        WM_SETCURSOR => {
            // Links, checkboxes and Copy show a hand cursor. Everything
            // else keeps the class cursor (the I-beam). The cursor position is
            // queried now, not cached from the last mouse move: a wheel scroll
            // or a resize moves the document under a still pointer.
            let hit_test = (lparam & 0xFFFF) as u16;
            if hit_test == HTCLIENT as u16 {
                let over_action = with_host(hwnd, |host| {
                    let mut point = POINT::default();
                    // SAFETY: `point` is a valid out pointer.
                    if unsafe { GetCursorPos(&mut point) } == 0 {
                        return false;
                    }
                    // SAFETY: `hwnd` is live and `point` is a valid in/out point.
                    unsafe { ScreenToClient(hwnd, &mut point) };
                    let (x, y) = (point.x as f32, point.y as f32);
                    host.app.has_action_at_point(x, y)
                })
                .unwrap_or(false);
                if over_action {
                    SetCursor(LoadCursorW(ptr::null_mut(), IDC_HAND));
                    return 1;
                }
            }
            DefWindowProcW(hwnd, message, wparam, lparam)
        }
        WM_SETFOCUS => {
            caret::settings_changed(hwnd);
            dispatch(hwnd, Event::Focus(true));
            0
        }
        WM_KILLFOCUS => {
            caret::release(hwnd);
            if GetCapture() == hwnd {
                ReleaseCapture();
            }
            // Some IMEs skip ENDCOMPOSITION on a focus transfer. Neither
            // echo suppression nor half a surrogate may outlive the focus.
            with_host(hwnd, |host| {
                host.last_double = None;
                host.ime = ImeState::default();
                host.surrogate = None;
            });
            dispatch(hwnd, Event::Focus(false));
            0
        }
        WM_VSCROLL => {
            if let Some(request) = scrollbar_request(hwnd, wparam) {
                dispatch(hwnd, Event::ScrollBar(request));
            }
            0
        }
        WM_COPY => {
            dispatch(hwnd, Event::Copy);
            0
        }
        WM_CUT => {
            dispatch(hwnd, Event::Cut);
            0
        }
        WM_PASTE => {
            dispatch(hwnd, Event::Paste);
            0
        }
        WM_QUERYENDSESSION => {
            typography::flush_zoom(hwnd);
            // Windows is shutting down or logging off: protect unsaved work
            // with the same prompt as WM_CLOSE. 1 allows the session to end,
            // 0 vetoes it.
            let dirty = with_host(hwnd, |host| host.app.is_dirty()).unwrap_or(false);
            if !dirty {
                1
            } else {
                match confirm_close(hwnd) {
                    ConfirmChoice::Save => {
                        // The host writes synchronously; a failed or cancelled
                        // save leaves the document dirty and vetoes shutdown.
                        dispatch(hwnd, Event::Save);
                        if with_host(hwnd, |host| host.app.is_dirty()).unwrap_or(false) {
                            0
                        } else {
                            1
                        }
                    }
                    ConfirmChoice::Discard => 1,
                    ConfirmChoice::Cancel => 0,
                }
            }
        }
        WM_PAINT => {
            // BeginPaint can re-enter the host. Release the borrow
            // before Windows computes the update region and asks for erase.
            let frame = with_host(hwnd, |host| present::Frame::prepare(hwnd, host));
            let mark = frame.as_ref().and_then(|f| f.caret);
            // Hide the native mark before painting a steady one. When
            // resuming blinking, erase the painted mark first.
            let blinking = mark.is_some_and(|at| !at.steady);
            if !blinking {
                caret::sync(hwnd, mark);
            }
            if let Some(frame) = &frame {
                frame.invalidate(hwnd);
            }
            let mut paint: PAINTSTRUCT = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut paint);
            if !dc.is_null() {
                let copy = frame.and_then(|frame| {
                    with_host(hwnd, |host| render_frame(dc, host, frame)).flatten()
                });
                EndPaint(hwnd, &paint);
                if blinking {
                    caret::sync(hwnd, mark);
                }
                if let Some(start) = copy {
                    let elapsed = start.elapsed();
                    with_host(hwnd, |host| {
                        if let Some(log) = host.app.latency_log() {
                            log.record("paint", crate::Phase::Present, elapsed);
                        }
                    });
                }
                code::tips::sync(hwnd);
            }
            0
        }
        WM_ERASEBKGND => 1,
        WM_CLOSE => {
            typography::flush_zoom(hwnd);
            // Ask the app: it closes the window (`Effect::Close`) or asks
            // save/discard/cancel first (`Effect::ConfirmClose`).
            dispatch(hwnd, Event::Close);
            0
        }
        WM_DESTROY => {
            caret::release(hwnd);
            let pointer = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Host;
            if !pointer.is_null() {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                #[cfg(feature = "uia")]
                {
                    (*pointer).a11y.detach();
                    crate::uia::destroyed(hwnd.cast());
                }
                drop(Box::from_raw(pointer));
            }
            // Only the last top-level frame ends the message loop.
            0
        }
        _ => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}

unsafe fn change_dpi(hwnd: HWND, dpi: u32) {
    // The font is DPI-scaled: recreate it at the new DPI (and the
    // configured size) and hand the new metrics to the app, which
    // re-lays out and re-clamps. On failure keep the old font *and*
    // the old metrics - recording the new DPI while still measuring
    // with the old font would lie about the scale.
    let (font_size, tab_width, family, design) = with_host(hwnd, |host| {
        (
            host.app.config().font_size,
            host.app.config().tab_width,
            host.app.config().font_family.clone(),
            host.app.config().font_design,
        )
    })
    .unwrap_or((
        crate::config::DEFAULT_FONT_SIZE,
        crate::config::DEFAULT_TAB_WIDTH,
        crate::config::DEFAULT_FONT_FAMILY.to_owned(),
        crate::FontDesign::System,
    ));
    if let Some(font) = GdiFont::new_for_dpi(dpi, font_size) {
        let inner = crate::dwrite_com::platform_metrics_for(&font, tab_width, &family, design);
        crate::dwrite_com::report_backend(inner.base().inner());
        // The app owns the metrics (and through them the font family
        // the painter draws with): there is no second host font to
        // keep in sync. The image store survives the font swap.
        with_host(hwnd, |host| {
            host.images.set_dpi(dpi);
            let metrics = crate::image::ImageMetrics::new(inner, host.images.clone());
            host.app.set_metrics(metrics);
        });
        dispatch(hwnd, Event::DpiChanged(dpi));
    }
    InvalidateRect(hwnd, ptr::null(), 0);
}

#[cfg(feature = "uia")]
unsafe fn update_accessible_origin(hwnd: HWND) {
    let mut point = POINT::default();
    if windows_sys::Win32::Graphics::Gdi::ClientToScreen(hwnd, &mut point) != 0 {
        with_host(hwnd, |host| host.a11y.set_origin(point.x, point.y));
    }
}

/// The double buffer, kept across paints.
///
/// Recreating a full-window compatible bitmap on every `WM_PAINT` was the M0
/// renderer's largest avoidable cost; the buffer is now recreated only when
/// the client size changes and deleted with the host.
struct BackBuffer {
    memory: HDC,
    bitmap: HBITMAP,
    /// The bitmap the memory DC had selected before ours; restored on release
    /// (it is a stock object owned by the DC, never deleted).
    previous: HGDIOBJ,
    frame: Option<((usize, usize), PaintPlan)>,
    width: i32,
    height: i32,
}

impl BackBuffer {
    fn new() -> Self {
        Self {
            memory: std::ptr::null_mut(),
            bitmap: std::ptr::null_mut(),
            previous: std::ptr::null_mut(),
            frame: None,
            width: 0,
            height: 0,
        }
    }

    /// Make the buffer a `width` x `height` bitmap compatible with `dc`,
    /// reusing the memory DC and only recreating the bitmap on a size change.
    ///
    /// # Safety
    ///
    /// `dc` must be a live device context.
    unsafe fn ensure(&mut self, dc: HDC, width: i32, height: i32) -> bool {
        if !self.memory.is_null() && self.width == width && self.height == height {
            return true;
        }
        // SAFETY: the handles are this value's own (checked non-null), and the
        // caller guarantees `dc`.
        unsafe {
            self.release_bitmap();
            if self.memory.is_null() {
                self.memory = CreateCompatibleDC(dc);
                if self.memory.is_null() {
                    return false;
                }
            }
            let bitmap = CreateCompatibleBitmap(dc, width, height);
            if bitmap.is_null() {
                return false;
            }
            let previous = SelectObject(self.memory, bitmap);
            if previous.is_null() {
                DeleteObject(bitmap);
                return false;
            }
            self.bitmap = bitmap;
            self.previous = previous;
            self.width = width;
            self.height = height;
            true
        }
    }

    /// Deselect and delete the bitmap, keeping the memory DC.
    ///
    /// # Safety
    ///
    /// The memory DC must be live (or null).
    unsafe fn release_bitmap(&mut self) {
        // SAFETY: the handles are this value's own; the previous object
        // belongs to the DC and is only reselected, never deleted.
        unsafe {
            if !self.bitmap.is_null() {
                SelectObject(self.memory, self.previous);
                DeleteObject(self.bitmap);
            }
        }
        self.frame = None;
        self.bitmap = std::ptr::null_mut();
        self.previous = std::ptr::null_mut();
        self.width = 0;
        self.height = 0;
    }
}

impl Drop for BackBuffer {
    fn drop(&mut self) {
        // SAFETY: releases this value's own GDI objects exactly once.
        unsafe {
            self.release_bitmap();
            if !self.memory.is_null() {
                DeleteDC(self.memory);
            }
        }
    }
}

#[cfg(test)]
unsafe fn paint_frame(hwnd: HWND, dc: HDC, host: &mut Host) {
    let frame = present::Frame::prepare(hwnd, host);
    render_frame(dc, host, frame);
}

/// Draw one frame into the paint DC through the retained double buffer.
///
/// The buffer is the whole client area, not the paint plan: during a coalesced
/// resize the plan still describes the old size, and the strip a growing window
/// exposed must be filled (the window class never erases its background).
///
/// # Safety
///
/// `dc` must be the live paint DC or a test canvas for this window.
unsafe fn render_frame(
    dc: HDC,
    host: &mut Host,
    frame: present::Frame,
) -> Option<std::time::Instant> {
    use std::time::Instant;
    let timing = host.app.latency_log().map(|_| Instant::now());
    let width = (frame.client.right - frame.client.left).max(1);
    let height = (frame.client.bottom - frame.client.top).max(1);
    let memory = draw_buffer(dc, host, frame)?;
    let copy = timing.and_then(|start| {
        host.app
            .latency_log()?
            .record("paint", crate::Phase::Raster, start.elapsed());
        Some(Instant::now())
    });
    // BeginPaint clips this copy to both external and application damage.
    BitBlt(dc, 0, 0, width, height, memory, 0, 0, SRCCOPY);
    if host.buffer.frame.is_none() {
        // GDI recovered a failed DirectWrite frame on the target's own
        // DC. Drop the target only after copying its pixels.
        host.text_target = None;
    }
    copy
}

/// The returned DC is owned by the host and valid only until the next
/// target change. Present immediately, under the same host borrow.
unsafe fn draw_buffer(dc: HDC, host: &mut Host, frame: present::Frame) -> Option<HDC> {
    let present::Frame {
        plan,
        redraw,
        client,
        ..
    } = frame;
    let width = (client.right - client.left).max(1);
    let height = (client.bottom - client.top).max(1);
    // GdiPainter clears its entire plan. A separate client clear is
    // needed only while growing the window ahead of the next layout.
    let full = RECT {
        left: 0,
        top: 0,
        right: width,
        bottom: height,
    };
    // Draw with the font family the app measures with: the metrics own it, so
    // a font-size change cannot leave layout and painting disagreeing. The
    // DirectWrite handle is cloned out so the app borrow ends before the
    // paint target is borrowed.
    let (font, dwrite, tab_width) = {
        let metrics = host.app.state().metrics();
        let text = metrics.base().base().inner();
        (
            text.gdi_font(),
            text.dwrite().cloned(),
            metrics.base().tab_width(),
        )
    };
    // Retain exactly one drawing surface. GDI and DirectWrite can share
    // the bitmap target's memory DC. This avoids a pair of full-width
    // copies and a pipeline flush for every visible line.
    let shared = dwrite.as_ref().and_then(|text| {
        crate::dwrite_com::frame_dc(&mut host.text_target, text, dc, width, height)
    });
    // SAFETY: the buffer, brushes and text target belong to the live host.
    unsafe {
        let memory = if let Some(memory) = shared {
            if !host.buffer.bitmap.is_null() {
                host.buffer.release_bitmap();
            }
            memory
        } else {
            if !host.buffer.ensure(dc, width, height) {
                return None;
            }
            host.buffer.memory
        };
        let key = (font.handle() as usize, memory as usize);
        let damage = match host
            .buffer
            .frame
            .as_ref()
            .filter(|(old, _)| *old == key)
            .map_or(Redraw::Full, |_| redraw)
        {
            Redraw::Full => {
                let (w, h) = plan.pixel_size();
                if w < width || h < height {
                    FillRect(memory, &full, host.brushes.background());
                }
                None
            }
            Redraw::Band(top, bottom) => Some((top, bottom)),
            Redraw::Reuse => {
                // A newly exposed window still needs a copy to its paint DC.
                return Some(memory);
            }
        };
        match dwrite.as_ref().filter(|_| shared.is_some()) {
            Some(dwrite) => {
                // Shaped text inside the GDI frame: the sink draws one line's
                // runs and the painter keeps every fill, highlight, caret and
                // chrome around them.
                let mut sink = crate::dwrite_com::DwriteTextSink::new(
                    dwrite,
                    &mut host.text_target,
                    &mut host.table_target,
                    width,
                    height,
                    tab_width,
                );
                GdiPainter::new(memory, &font, &host.brushes)
                    .with_damage(damage)
                    .with_native_find(host.find_fields.as_ref().map(|fields| fields.count_bounds))
                    .with_text_sink(&mut sink)
                    .paint(&plan);
                if sink.failed {
                    // A partial DirectWrite pass may have left glyphs in
                    // the same bitmap. Restore all backgrounds before GDI.
                    FillRect(memory, &full, host.brushes.background());
                    GdiPainter::new(memory, &font, &host.brushes)
                        .with_native_find(
                            host.find_fields.as_ref().map(|fields| fields.count_bounds),
                        )
                        .paint(&plan);
                    host.buffer.frame = None;
                    return Some(memory);
                }
            }
            None => {
                // No shaping backend: release its cached paint target, the
                // frame is drawn entirely by GDI.
                host.text_target = None;
                GdiPainter::new(memory, &font, &host.brushes)
                    .with_damage(damage)
                    .with_native_find(host.find_fields.as_ref().map(|fields| fields.count_bounds))
                    .paint(&plan);
            }
        }
        host.buffer.frame = Some((key, plan));
        Some(memory)
    }
}

/// Create the app and its font and attach them to the window.
///
/// # Safety
///
/// `hwnd` must be a live window.
unsafe fn create_host(hwnd: HWND) -> bool {
    // Settings load best-effort: a missing or malformed file is the defaults
    // (with a warning for the malformed one, shown once the window exists).
    attach_host(hwnd, frame::document_settings())
}

const FIND_READY: u32 = windows_sys::Win32::UI::WindowsAndMessaging::WM_APP + 41;
const IMAGES_READY: u32 = windows_sys::Win32::UI::WindowsAndMessaging::WM_APP + 38;

/// Attach the editor with the supplied settings. The isolated native tests
/// use defaults and never load the user's profile.
unsafe fn attach_host(hwnd: HWND, loaded: crate::config::LoadedConfig) -> bool {
    let config = loaded.config.clone();
    let load_warnings = loaded.warnings.clone();
    let Some(font) = GdiFont::new_at(hwnd, config.font_size) else {
        return false;
    };
    let target = hwnd as usize;
    let images = ImageStore::background(move || {
        // A pointer-free signal. A destroyed or reused HWND cannot consume
        // another document's data because only its receiver owns the reply.
        windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
            target as HWND,
            IMAGES_READY,
            0,
            0,
        );
    });
    let mut client = windows_sys::Win32::Foundation::RECT::default();
    GetClientRect(hwnd, &mut client);
    let width = (client.right - client.left) as f32;
    let height = (client.bottom - client.top) as f32;
    // Startup has no readable column yet (the config's is applied by the
    // DpiChanged dispatch below), so images scale to the full client width.
    images.set_dpi(GetDpiForWindow(hwnd));
    images.set_max_width(width);
    let metrics = crate::image::ImageMetrics::new(
        crate::dwrite_com::platform_metrics_for(
            &font,
            config.tab_width,
            &config.font_family,
            config.font_design,
        ),
        images.clone(),
    );
    crate::dwrite_com::report_backend(metrics.base().base().inner());
    // Opt-in latency log: KERN_LATENCY_LOG names the file. Attached before any
    // event is dispatched so the first open is measured too. An unusable path
    // is reported on stderr (visible from a console) and the app runs without
    // a log - a diagnostic must never block startup.
    let latency = setup_from_env();
    if let Some(error) = &latency.error {
        eprintln!("kern-shell: latency log disabled: {error}");
    }
    let app = App::new(metrics, width.max(1.0), height.max(1.0))
        .with_control_font(
            |m| m.base().base().inner().gdi_font().ui_height(),
            |m, s| m.base().base().inner().gdi_font().ui_width(s),
        )
        .with_image_store(images.clone())
        .with_loaded_config(loaded)
        .with_latency_log(latency.log);
    let mut app = if frame::managed(hwnd) {
        app.with_desktop().with_background_find(move || {
            windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
                target as HWND,
                FIND_READY,
                0,
                0,
            );
        })
    } else {
        app
    };
    let _ = app.set_system_palette(appearance::system(false));
    let palette = *app.palette();
    let title = wide(&app.title());
    let scroll = app.scroll_metrics();
    // The brushes live as long as the window: a failed allocation aborts the
    // host instead of painting without them.
    let Some(brushes) = GdiBrushes::new(&palette) else {
        return false;
    };
    let host = Box::new(Host {
        app,
        headings: Default::default(),
        spelling: Default::default(),
        code: Default::default(),
        caret: Default::default(),
        tips: None,
        pending_menu: None,
        find_fields: None,
        updating_find: false,
        images,
        palette,
        brushes,
        buffer: BackBuffer::new(),
        text_target: None,
        table_target: None,
        ime: ImeState::default(),
        surrogate: None,
        in_size_move: false,
        wheel_remainder: 0,
        pending_zoom: None,
        pending_resize: None,
        last_double: None,
        drag_scroll: None,
        #[cfg(feature = "uia")]
        a11y: crate::uia::A11yHost::for_window(hwnd as usize),
    });
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(host) as isize);
    SetWindowTextW(hwnd, title.as_ptr());
    // The scrollbar starts where the app is; later changes arrive as effects.
    apply_scroll_info(hwnd, scroll);
    // The initial monitor's DPI is not delivered as a `WM_DPICHANGED`.
    dispatch(hwnd, Event::DpiChanged(GetDpiForWindow(hwnd)));
    if !load_warnings.is_empty() {
        let message = load_warnings
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        warning_box(
            hwnd,
            &format!("Some settings could not be used:\n\n{message}"),
        );
    }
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
    use crate::ShellAction::{ResetZoom, ZoomIn, ZoomOut};
    let zoom = matches!(&event, Event::Key(key) if matches!(shell_shortcut(*key),Some(ZoomIn | ZoomOut | ResetZoom)));
    dispatch_inner(hwnd, event, zoom);
}

unsafe fn dispatch_inner(hwnd: HWND, event: Event, zoom: bool) {
    let reposition = matches!(event, Event::Resize { .. } | Event::DpiChanged(_));
    let mut abandon = false;
    let quiet = matches!(
        &event,
        Event::FileTick | Event::ImagesReady | Event::FindReady
    );
    let activate_find = match &event {
        Event::FindOpen | Event::FindToggleReplace | Event::FindCommand(_) => true,
        Event::Key(key) => {
            key.key == Key::Tab
                || matches!(
                    shell_shortcut(*key),
                    Some(crate::ShellAction::Find | crate::ShellAction::Replace)
                )
        }
        Event::Mouse(mouse) => mouse.kind == MouseKind::Down,
        _ => false,
    };
    // The accessibility notification is collected under the host borrow and
    // delivered after it: UIA event delivery can pump the STA and re-enter
    // this window procedure, and a second `&mut Host` must never alias the
    // first.
    #[cfg(feature = "uia")]
    let mut notification = None;
    let mut effects = match with_host(hwnd, |host| {
        let was_active = host.ime.is_composing() && !host.app.composition_abandoned();
        let typing = matches!(
            &event,
            Event::Key(_) | Event::Text(_) | Event::Composition(_)
        );
        let effects = host.app.handle(event);
        if typing && effects.contains(&Effect::Repaint) {
            caret::typing(hwnd, host);
        }
        abandon = was_active && host.app.composition_abandoned();
        if quiet && effects.is_empty() {
            return effects;
        }
        // Publish the new state (no COM/UIA call) while the app is borrowed.
        #[cfg(feature = "uia")]
        {
            notification = host.a11y.publish(&host.app);
        }
        effects
    }) {
        Some(effects) => effects,
        None => return,
    };
    if quiet && effects.is_empty() {
        return;
    }
    // IMM can synchronously deliver another window message. Release the host
    // borrow before asking it to discard input that lost its original target.
    if abandon {
        cancel_ime_composition(hwnd);
    } else if reposition && with_host(hwnd, |h| h.ime.is_composing()).unwrap_or(false) {
        position_composition_window(hwnd);
    }
    if zoom {
        typography::coalesce_zoom(hwnd, &mut effects);
    }
    // Dispatch the outbound event off the synchronous window call.
    #[cfg(feature = "uia")]
    if let Some(notification) = notification {
        notification.defer();
    }
    apply_effects(hwnd, effects);
    if IsWindow(hwnd) != 0 {
        find::sync(hwnd, activate_find);
        frame::sidebar::changed(hwnd);
    }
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
                present::request(hwnd);
            }
            Effect::SetFindStrip(_) => {
                // The strip is part of the paint plan; the app already holds
                // the open/closed state this effect reports.
                present::request(hwnd);
            }
            Effect::SetCodeClipboard { text, target } => {
                if !code::copy(hwnd, target, &text) {
                    warning_box(hwnd, "Kern couldn't copy this code to the clipboard.");
                }
            }
            Effect::SetClipboard(text) => {
                if !set_clipboard(hwnd, &text) {
                    warning_box(hwnd, "Kern couldn't copy this text to the clipboard.");
                }
            }
            Effect::SetMarkdownClipboard(text) => {
                if !clipboard::put(hwnd, &text, clipboard::Content::Markdown) {
                    warning_box(hwnd, "Kern couldn't copy this Markdown to the clipboard.");
                }
            }
            Effect::SetRichClipboard {
                text,
                markdown,
                html,
                cut,
            } => {
                if let Some(serial) = clipboard::put_fragment(hwnd, &text, &markdown, &html) {
                    if let Some(target) = cut {
                        dispatch(hwnd, Event::FragmentCopied(target, serial));
                    }
                } else {
                    warning_box(
                        hwnd,
                        "Kern couldn't copy this text to the clipboard. The selection was kept.",
                    );
                }
            }
            Effect::CutToClipboard { text, target } => {
                if set_clipboard(hwnd, &text) {
                    dispatch(hwnd, Event::CutCopied(target));
                } else {
                    warning_box(
                        hwnd,
                        "Kern couldn't copy this text to the clipboard. The selection was kept.",
                    );
                }
            }
            Effect::FollowDocument(link) => frame::follow_document(hwnd, link),
            Effect::OpenUrl(url) => {
                // The app already checked the scheme allowlist; this is only
                // the OS hand-off. A result <= 32 is a ShellExecuteW failure
                // code, not an instance handle.
                let operation = wide("open");
                let target = wide(&url);
                // SAFETY: both strings are NUL-terminated and live for the
                // call; the window is only the owner of any error UI.
                let result = ShellExecuteW(
                    hwnd,
                    operation.as_ptr(),
                    target.as_ptr(),
                    ptr::null(),
                    ptr::null(),
                    SW_SHOWNORMAL,
                );
                if result as isize <= 32 {
                    warning_box(hwnd, &format!("Could not open {url}"));
                }
            }
            Effect::RequestClipboard | Effect::RequestPlainClipboard => {
                // Read before dispatching: the clipboard call may block and
                // must not run inside a host borrow.
                let plain = matches!(effect, Effect::RequestPlainClipboard)
                    || with_host(hwnd, |host| host.app.find_focused()).unwrap_or(true);
                dispatch(hwnd, clipboard::paste(hwnd, plain));
            }
            Effect::SetScrollInfo(metrics) => apply_scroll_info(hwnd, metrics),
            Effect::SetTitle(title) => {
                SetWindowTextW(hwnd, wide(&title).as_ptr());
                frame::title_changed(hwnd, &title);
            }
            Effect::Save { path, contents } => {
                // Ask outside the Host borrow: MessageBoxW runs a nested message loop.
                let Some(check) = with_host(hwnd, |host| host.app.save_conflicts_with(&path))
                else {
                    return;
                };
                let result = check.and_then(|changed| {
                    if changed {
                        let question = wide(&format!(
                            "{} changed on disk or was deleted.\n\nOverwrite it with your edits? Choose No to keep editing or save a copy with Save As.",
                            path.display()
                        ));
                        if MessageBoxW(frame::owner(hwnd), question.as_ptr(), wide("Kern").as_ptr(),
                            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2) != IDYES {
                            return Ok(Event::SaveCancelled);
                        }
                    }
                    write_atomic_bytes(&path, &contents).map(|()| Event::Saved)
                });
                match result {
                    Ok(event) => dispatch(hwnd, event),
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
            Effect::Window(action) => frame::command(frame::owner(hwnd), action),
            Effect::OpenDialog => finish_open_dialog(hwnd, open_file_dialog(hwnd)),
            Effect::QuickOpenDialog(directory) => finish_open_dialog(
                hwnd,
                quick_open::show(frame::owner(hwnd), directory.as_deref()),
            ),
            Effect::OpenPath(path) => {
                frame::open_path(hwnd, Some(path));
            }
            Effect::ExportDialog => export::start(hwnd),
            Effect::SaveAsDialog => {
                let current =
                    with_host(hwnd, |host| host.app.path().map(Path::to_path_buf)).flatten();
                match write_dialog(hwnd, current.as_deref(), "Save As", file_filter(), 1) {
                    Ok(Some((path, _))) if export::busy(&path) => {
                        warning_box(
                            hwnd,
                            "Kern is exporting a copy to this file. Choose another name.",
                        );
                        dispatch(hwnd, Event::SaveAsPath(None));
                    }
                    Ok(path) => dispatch(hwnd, Event::SaveAsPath(path.map(|(path, _)| path))),
                    Err(message) => {
                        message_box(hwnd, &message);
                        dispatch(hwnd, Event::SaveAsPath(None));
                    }
                }
            }
            Effect::ShowError(message) => message_box(hwnd, &message),
            Effect::ShowWarning(message) => warning_box(hwnd, &message),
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
            Effect::ConfirmNew => {
                let choice = confirm_unsaved(
                    hwnd,
                    "This document has unsaved changes.\n\nSave before starting a new document?",
                );
                dispatch(hwnd, Event::NewConfirmed(choice));
            }
            Effect::Close => {
                typography::flush_zoom(hwnd);
                frame::close_tab(hwnd);
                return;
            }
            Effect::SetPalette(palette) => {
                // The app changed its palette (saved or not - a read-only
                // config still applies in memory): the retained brushes must
                // follow before the next paint, warning box or not.
                let mut brushes_failed = false;
                with_host(hwnd, |host| {
                    if host.palette == palette {
                        return;
                    }
                    match GdiBrushes::new(&palette) {
                        Some(brushes) => {
                            host.palette = palette;
                            host.brushes = brushes;
                            if let Some(fields) = &host.find_fields {
                                fields.invalidate_colors();
                            }
                        }
                        None => brushes_failed = true,
                    }
                });
                frame::appearance_changed(hwnd, palette);
                if brushes_failed {
                    // GdiPainter falls back to frame-local brushes when the
                    // retained set is stale, so the frame stays consistent;
                    // the next palette change retries the retained set.
                    warning_box(
                        hwnd,
                        "Could not rebuild the window colors; painting with per-frame colors.",
                    );
                }
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            Effect::Preferences => preferences::open(hwnd),
            Effect::ChooseFont => typography::choose(hwnd),
            Effect::EditLink(draft) => links::edit(hwnd, draft),
            Effect::SaveConfig(config) => {
                // A later config write also contains the current font size.
                typography::drop_pending(hwnd);
                if frame::managed(hwnd) {
                    frame::settings(hwnd, &config);
                }
                // The app already applied the settings and synced the palette
                // (`SetPalette`): this arm only writes the file.
                if let Some(path) = config_path() {
                    if let Err(error) = config.save(&path) {
                        warning_box(
                            hwnd,
                            &format!("Could not save settings to {}: {error}", path.display()),
                        );
                    }
                } else {
                    // No %APPDATA%/XDG base: the change is applied in memory
                    // but cannot be persisted, and that must not be silent.
                    warning_box(
                        hwnd,
                        "Could not find the settings folder; this change will not be saved.",
                    );
                }
                InvalidateRect(hwnd, ptr::null(), 0);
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
    text_box(hwnd, message, MB_ICONERROR);
}

/// Show a modal warning box.
///
/// # Safety
///
/// `hwnd` must be a live window or null.
unsafe fn warning_box(hwnd: HWND, message: &str) {
    text_box(hwnd, message, MB_ICONWARNING);
}

/// Show one modal message with `icon` and an OK button.
///
/// # Safety
///
/// `hwnd` must be a live window or null.
unsafe fn text_box(hwnd: HWND, message: &str, icon: u32) {
    let message = wide(message);
    let caption = wide("Kern");
    MessageBoxW(
        frame::owner(hwnd),
        message.as_ptr(),
        caption.as_ptr(),
        MB_OK | icon,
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
        frame::owner(hwnd),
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
unsafe fn confirm_close(hwnd: HWND) -> ConfirmChoice {
    // SAFETY: the caller guarantees the window handle.
    unsafe {
        confirm_unsaved(
            hwnd,
            "This document has unsaved changes.\n\nSave before closing?",
        )
    }
}

/// Ask save/discard/cancel about unsaved work, with `question` as the prompt.
///
/// # Safety
///
/// `hwnd` must be a live window or null.
unsafe fn confirm_unsaved(hwnd: HWND, question: &str) -> ConfirmChoice {
    let message = wide(question);
    let caption = wide("Kern");
    // SAFETY: both strings are NUL-terminated and live for the call; the
    // window is only the owner of the modal box.
    match unsafe {
        MessageBoxW(
            frame::owner(hwnd),
            message.as_ptr(),
            caption.as_ptr(),
            MB_YESNOCANCEL | MB_ICONWARNING,
        )
    } {
        IDYES => ConfirmChoice::Save,
        IDNO => ConfirmChoice::Discard,
        // Cancel - and any dialog failure - keeps the document.
        _ => ConfirmChoice::Cancel,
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

unsafe fn finish_open_dialog(hwnd: HWND, result: Result<Option<PathBuf>, String>) {
    if IsWindow(hwnd) == 0 {
        return;
    }
    match result {
        Ok(path) => frame::open_path(hwnd, path),
        Err(message) => {
            message_box(hwnd, &message);
            dispatch(hwnd, Event::OpenPath(None));
        }
    }
}

/// Run the open dialog; `Some` is the chosen path, `Ok(None)` a user cancel.
///
/// # Safety
///
/// `hwnd` must be a live window or null.
unsafe fn open_file_dialog(hwnd: HWND) -> Result<Option<PathBuf>, String> {
    pick_file(hwnd, "Open", &file_filter())
}

unsafe fn pick_file(hwnd: HWND, title: &str, filter: &[u16]) -> Result<Option<PathBuf>, String> {
    pick_for(hwnd, frame::owner(hwnd), title, filter)
}

unsafe fn pick_for(
    hwnd: HWND,
    owner: HWND,
    title: &str,
    filter: &[u16],
) -> Result<Option<PathBuf>, String> {
    let mut buffer = [0u16; DIALOG_BUFFER];
    let title = wide(title);
    use std::os::windows::ffi::OsStrExt;
    let directory = with_host(hwnd, |h| {
        h.app
            .path()
            .and_then(Path::parent)
            .map(|dir| dir.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>())
    })
    .flatten();
    let mut dialog = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrFilter: filter.as_ptr(),
        lpstrFile: buffer.as_mut_ptr(),
        nMaxFile: buffer.len() as u32,
        lpstrTitle: title.as_ptr(),
        lpstrInitialDir: directory.as_ref().map_or(ptr::null(), |d| d.as_ptr()),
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
unsafe fn write_dialog(
    hwnd: HWND,
    current: Option<&Path>,
    title: &str,
    filter: Vec<u16>,
    choice: u32,
) -> Result<Option<(PathBuf, u32)>, String> {
    let mut buffer = [0u16; DIALOG_BUFFER];
    fill_buffer(&mut buffer, current);
    let title = wide(title);
    let extension = wide("md");
    let mut dialog = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: frame::owner(hwnd),
        lpstrFilter: filter.as_ptr(),
        lpstrFile: buffer.as_mut_ptr(),
        nMaxFile: buffer.len() as u32,
        lpstrTitle: title.as_ptr(),
        nFilterIndex: choice,
        lpstrDefExt: extension.as_ptr(),
        Flags: OFN_EXPLORER | OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..OPENFILENAMEW::default()
    };
    if GetSaveFileNameW(&mut dialog) != 0 {
        Ok(path_from_buffer(&buffer).map(|path| (path, dialog.nFilterIndex)))
    } else {
        dialog_result().map(|_| None)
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

/// The mouse message carries the state at the press, even if setting
/// focus or capturing the mouse pumped another message in the meantime.
fn mouse_modifiers(wparam: WPARAM) -> Modifiers {
    const MK_SHIFT: usize = 4;
    const MK_CONTROL: usize = 8;
    Modifiers {
        ctrl: wparam & MK_CONTROL != 0,
        shift: wparam & MK_SHIFT != 0,
        // SAFETY: Windows supplies Alt separately for mouse input.
        alt: unsafe { GetKeyState(VK_MENU as i32) < 0 },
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

/// Read one composition string (`kind`: `GCS_COMPSTR` or `GCS_RESULTSTR`).
///
/// `None` when the window has no IME context or the query fails; an empty
/// string is returned as `Some("")` because an empty result is still a
/// meaningful commit (the view treats it as a cancel).
///
/// # Safety
///
/// `hwnd` must be a live window.
unsafe fn ime_composition_string(hwnd: HWND, kind: u32) -> Option<String> {
    let context = ImmGetContext(hwnd);
    if context.is_null() {
        return None;
    }
    let text = read_composition_string(context, kind);
    ImmReleaseContext(hwnd, context);
    text
}

/// A single input message may finalize one syllable and begin another.
/// A zero-length next string is a cleared preedit, not a new composition.
unsafe fn deliver_composition(hwnd: HWND, result: Option<String>, update: Option<String>) {
    let committed = result.is_some();
    if let Some(text) = result {
        dispatch(hwnd, Event::Composition(CompositionEvent::Commit(text)));
    }
    if let Some(text) = update.filter(|s| !committed || !s.is_empty()) {
        dispatch(hwnd, Event::Composition(CompositionEvent::Update(text)));
    }
}

/// [`ime_composition_string`] on an already-acquired context.
///
/// # Safety
///
/// `context` must be a live input context.
unsafe fn read_composition_string(context: HIMC, kind: u32) -> Option<String> {
    // A NULL buffer asks for the byte length only.
    let bytes = ImmGetCompositionStringW(context, kind, ptr::null_mut(), 0);
    if bytes < 0 || bytes % 2 != 0 {
        return None;
    }
    let mut units = vec![0u16; bytes as usize / std::mem::size_of::<u16>()];
    if bytes > 0 {
        let copied =
            ImmGetCompositionStringW(context, kind, units.as_mut_ptr().cast(), bytes as u32);
        if copied < 0 || copied > bytes || copied % 2 != 0 {
            return None;
        }
        units.truncate(copied as usize / std::mem::size_of::<u16>());
    }
    Some(String::from_utf16_lossy(&units))
}

/// The input cell belongs to whichever control owns the keyboard.
fn composition_cell(host: &Host) -> Option<kern_view::Rect> {
    let app = &host.app;
    let state = app.state();
    let height = state.metrics().line_height();
    if app.picker_open() {
        // A completed or abandoned filter composition has no document
        // caret. Leave the candidate at its last position in that case.
        return app.native_picker_input();
    }
    if app.find_focused() {
        let replace = app.find_field() == Some(crate::FindField::Replace);
        let strip = app.find_rect()?;
        let count = if app.find()?.replace_visible() {
            2.
        } else {
            1.
        };
        let height = ((strip.height - 8.) / count).max(1.);
        let y = strip.y + 4.0 + if replace { height } else { 0.0 };
        return Some(kern_view::Rect::new(
            (height * 4.0).min(state.width()),
            y,
            0.,
            height,
        ));
    }
    Some(state.caret_rect().map_or_else(
        || kern_view::Rect::new(state.inset(), 0., 0., height),
        |rect| kern_view::Rect::new(rect.x, rect.y - state.scroll(), 0., rect.height),
    ))
}

/// Move the IME composition/candidate window to the caret.
///
/// # Safety
///
/// `hwnd` must be a live window.
unsafe fn position_composition_window(hwnd: HWND) {
    let Some(cell) = with_host(hwnd, |host| composition_cell(host)).flatten() else {
        return;
    };
    let context = ImmGetContext(hwnd);
    if context.is_null() {
        return;
    }
    let (x, y, height) = (cell.x, cell.y, cell.height);
    let form = COMPOSITIONFORM {
        dwStyle: CFS_POINT,
        ptCurrentPos: POINT {
            x: x.round() as i32,
            y: y.round() as i32,
        },
        rcArea: RECT::default(),
    };
    ImmSetCompositionWindow(context, &form);
    let candidate = CANDIDATEFORM {
        dwIndex: 0,
        dwStyle: CFS_EXCLUDE,
        ptCurrentPos: form.ptCurrentPos,
        rcArea: RECT {
            left: x.floor() as i32,
            right: cell.right().ceil() as i32 + 1,
            top: y.floor() as i32,
            bottom: (y + height).ceil() as i32,
        },
    };
    ImmSetCandidateWindow(context, &candidate);
    ImmReleaseContext(hwnd, context);
}

/// Whether a modal overlay (the settings sheet or the list overlay) is open in
/// `hwnd`'s app.
///
/// # Safety
///
/// `hwnd` must be a live window.
unsafe fn modal_open(hwnd: HWND) -> bool {
    with_host(hwnd, |host| host.app.modal_open()).unwrap_or(false)
}

/// Discard the IME's live composition so its text cannot commit later.
///
/// # Safety
///
/// `hwnd` must be a live window.
unsafe fn cancel_ime_composition(hwnd: HWND) {
    let context = ImmGetContext(hwnd);
    if context.is_null() {
        return;
    }
    // SAFETY: `context` is a live input context acquired above.
    unsafe { ImmNotifyIME(context, NI_COMPOSITIONSTR, CPS_CANCEL, 0) };
    ImmReleaseContext(hwnd, context);
}

/// Translate a virtual-key code into a [`Key`], when it is a key the keymap can
/// decide without the character message.
///
/// Letters are only translated for a Ctrl or Alt chord (exactly one of the
/// two): a plain letter - and an AltGr (Ctrl+Alt) letter - must reach
/// `WM_CHAR` as text, or it would insert twice.
fn key_from_vk(vk: u16, modifiers: Modifiers) -> Option<Key> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        VK_0, VK_1, VK_9, VK_ADD, VK_NUMPAD0, VK_OEM_MINUS, VK_OEM_PLUS, VK_SUBTRACT,
    };
    let shortcut = modifiers.ctrl ^ modifiers.alt;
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
        // VK_A..VK_Z are ASCII capitals. The keymap and the shell decide
        // what is bound, so adding a command needs no second allowlist.
        VK_A..=VK_Z if shortcut => Key::Char((vk as u8).to_ascii_lowercase() as char),
        VK_OEM_COMMA if shortcut => Key::Char(','),
        VK_OEM_PLUS | VK_ADD if shortcut => Key::Char('='),
        VK_OEM_MINUS | VK_SUBTRACT if shortcut => Key::Char('-'),
        VK_1..=VK_9 if shortcut => Key::Char(vk as u8 as char),
        VK_0 | VK_NUMPAD0 if shortcut => Key::Char('0'),
        _ => return None,
    })
}

/// Client coordinates of a mouse message: the two 16-bit halves of `lparam`
/// are signed.
fn mouse_position(lparam: LPARAM) -> (f32, f32) {
    let x = (lparam & 0xFFFF) as u16 as i16 as f32;
    let y = ((lparam >> 16) & 0xFFFF) as u16 as i16 as f32;
    (x, y)
}

/// Translate a `WM_VSCROLL` into a scrollbar request.
///
/// # Safety
///
/// `hwnd` must be a live window.
unsafe fn scrollbar_request(hwnd: HWND, wparam: WPARAM) -> Option<ScrollBarEvent> {
    let code = (wparam & 0xFFFF) as u16 as i32;
    Some(match code {
        SB_LINEUP => ScrollBarEvent::LineUp,
        SB_LINEDOWN => ScrollBarEvent::LineDown,
        SB_PAGEUP => ScrollBarEvent::PageUp,
        SB_PAGEDOWN => ScrollBarEvent::PageDown,
        SB_TOP => ScrollBarEvent::Top,
        SB_BOTTOM => ScrollBarEvent::Bottom,
        SB_THUMBTRACK | SB_THUMBPOSITION => {
            // The 16-bit thumb position in `wparam` is not the pixel offset;
            // `nTrackPos` is. A failed query must not become "scroll to top"
            // (F-TR-006): ignore the request instead.
            let mut info = SCROLLINFO {
                cbSize: std::mem::size_of::<SCROLLINFO>() as u32,
                fMask: SIF_TRACKPOS,
                ..SCROLLINFO::default()
            };
            // SAFETY: `info` is a valid out pointer for this window.
            let ok = unsafe { GetScrollInfo(hwnd, SB_VERT, &mut info) };
            if ok == 0 {
                return None;
            }
            ScrollBarEvent::Thumb(info.nTrackPos as f32)
        }
        _ => return None,
    })
}

/// Apply the app's scrollbar metrics to the window's vertical scrollbar.
///
/// # Safety
///
/// `hwnd` must be a live window.
unsafe fn apply_scroll_info(hwnd: HWND, metrics: ScrollMetrics) {
    // Win32 range semantics: with a page, the thumb's largest position is
    // `nMax - nPage + 1`. It is built from the app's own maximum scroll
    // position (`max - page`) so the thumb reaches the document end exactly
    // instead of leaving a rounding gap (F-TR-007):
    //   nMax = round(max - page) + nPage - 1
    let page = metrics.page.round().max(0.0) as i32;
    let max_scroll = (metrics.max - metrics.page).max(0.0);
    let info = SCROLLINFO {
        cbSize: std::mem::size_of::<SCROLLINFO>() as u32,
        // Reserve the gutter even for an empty document. Hiding the bar
        // changes the client width and makes opening a long file wrap twice.
        fMask: SIF_RANGE | SIF_PAGE | SIF_POS | SIF_DISABLENOSCROLL,
        nMin: 0,
        nMax: (max_scroll.round() as i32).saturating_add(page - 1).max(0),
        nPage: page.max(0) as u32,
        nPos: metrics.position.round() as i32,
        nTrackPos: 0,
    };
    // SAFETY: `info` is a valid SCROLLINFO for the call and the window is live.
    unsafe { present::scroll(hwnd, &info) };
}

#[cfg(test)]
mod tests;
