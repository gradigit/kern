//! The optional notification-area icon outlives the last document. A
//! hidden top-level window receives Explorer restart broadcasts, tray
//! callbacks and requests from subsequent launches. No host, document,
//! renderer or periodic document timer is needed in the idle state.
use super::{
    active, close_group, config_path, create, documents, normalized, open, stamp, wide, windows,
    Closing, Config, IDI_KERN,
};
use std::{
    cell::{Cell, RefCell},
    io,
    path::PathBuf,
    ptr,
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
    System::LibraryLoader::GetModuleHandleW,
    UI::{Shell::*, WindowsAndMessaging::*},
};

mod forward;
mod startup;
pub(super) const LOGIN_ARGUMENT: &str = startup::ARG;

const CLASS: &str = "KernBackgroundWindow";
const ICON_ID: u32 = 1;
const NOTIFY: u32 = WM_APP + 47;
const OPEN: usize = 2901;
const EXIT: usize = 2902;
const RETRY: usize = 2903;
// NIN_KEYSELECT is defined in shellapi.h as NIN_SELECT | NINF_KEY.
const KEY_SELECT: u32 = NIN_SELECT | 1;
thread_local! {
    static WINDOW:Cell<HWND>=const{Cell::new(ptr::null_mut())};
    static RESTART:Cell<u32>=const{Cell::new(0)};
    static EXITING:Cell<bool>=const{Cell::new(false)};
}

pub(in crate::win32) fn enabled() -> bool {
    !WINDOW.get().is_null()
}

unsafe fn icon(window: HWND) -> NOTIFYICONDATAW {
    let mut data = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uID: ICON_ID,
        uFlags: NIF_ICON | NIF_TIP | NIF_MESSAGE | NIF_SHOWTIP,
        uCallbackMessage: NOTIFY,
        hIcon: LoadIconW(GetModuleHandleW(ptr::null()), IDI_KERN as *const u16),
        ..Default::default()
    };
    if data.hIcon.is_null() {
        data.hIcon = LoadIconW(ptr::null_mut(), IDI_APPLICATION);
    }
    let tip = wide("Kern");
    data.szTip[..tip.len()].copy_from_slice(&tip);
    data
}

unsafe fn add_icon(window: HWND) -> bool {
    let mut data = icon(window);
    if Shell_NotifyIconW(NIM_ADD, &data) == 0 && Shell_NotifyIconW(NIM_MODIFY, &data) == 0 {
        return false;
    }
    data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
    Shell_NotifyIconW(NIM_SETVERSION, &data);
    true
}

unsafe fn start() -> io::Result<()> {
    if enabled() {
        return Ok(());
    }
    let instance = GetModuleHandleW(ptr::null());
    let class = wide(CLASS);
    let mut existing = WNDCLASSW::default();
    if GetClassInfoW(instance, class.as_ptr(), &mut existing) == 0 {
        let wc = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance,
            lpszClassName: class.as_ptr(),
            ..Default::default()
        };
        if RegisterClassW(&wc) == 0 {
            return Err(io::Error::last_os_error());
        }
    }
    RESTART.set(RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()));
    let window = CreateWindowExW(
        WS_EX_TOOLWINDOW,
        class.as_ptr(),
        wide(&forward::name()).as_ptr(),
        WS_POPUP,
        0,
        0,
        0,
        0,
        ptr::null_mut(),
        ptr::null_mut(),
        instance,
        ptr::null(),
    );
    if window.is_null() {
        return Err(io::Error::last_os_error());
    }
    WINDOW.set(window);
    if !add_icon(window) {
        // At sign-in Explorer can be starting up at the same time as
        // Kern. Keep the window available to receive TaskbarCreated.
        if SetTimer(window, RETRY, 1500, None) == 0 {
            stop();
            return Err(io::Error::other(
                "Windows could not create the notification icon.",
            ));
        }
    }
    Ok(())
}

pub(super) unsafe fn stop() {
    let window = WINDOW.replace(ptr::null_mut());
    if !window.is_null() {
        KillTimer(window, RETRY);
        Shell_NotifyIconW(NIM_DELETE, &icon(window));
        DestroyWindow(window);
    }
}

pub(super) enum Launch {
    Normal,
    Hidden,
    Forwarded,
}

pub(super) unsafe fn launch(paths: &[PathBuf], login: bool, opted: bool) -> io::Result<Launch> {
    if !opted {
        // A disabled or removed registration can race with sign-in.
        return Ok(if login {
            Launch::Forwarded
        } else {
            Launch::Normal
        });
    }
    let claim = forward::Claim::acquire()?;
    let existing = forward::existing();
    if !existing.is_null() {
        drop(claim);
        if login || forward::send(existing, paths) {
            return Ok(Launch::Forwarded);
        }
        return Err(io::Error::other(
            "The running copy of Kern did not respond.",
        ));
    }
    start()?;
    Ok(if login {
        Launch::Hidden
    } else {
        Launch::Normal
    })
}

/// Apply a deliberate preference change. Background registration is
/// never created by simply reading a profile or writing recent paths.
pub(in crate::win32) unsafe fn change(config: &Config) -> io::Result<()> {
    let path = config_path().ok_or_else(|| io::Error::other("Settings folder unavailable."))?;
    let previous = enabled();
    let _claim = forward::Claim::acquire()?;
    if config.keep_running && !previous {
        if !forward::existing().is_null() {
            return Err(io::Error::other(
                "Kern is already running in the notification area.",
            ));
        }
        start()?;
    }
    let result = (|| {
        let changed = startup::set(config.keep_running)?;
        if let Err(e) = config.save(&path) {
            if changed {
                startup::set(!config.keep_running)?;
            }
            return Err(io::Error::other(e));
        }
        Ok(())
    })();
    if (!previous && result.is_err()) || (!config.keep_running && result.is_ok()) {
        stop();
    }
    result
}

unsafe fn show(paths: Vec<PathBuf>) {
    let Some(window) = windows()
        .last()
        .copied()
        .or_else(|| create(ptr::null_mut(), None))
    else {
        return;
    };
    if IsIconic(window) != 0 {
        ShowWindow(window, SW_RESTORE);
    }
    SetForegroundWindow(GetLastActivePopup(window));
    for path in paths {
        open(window, path);
    }
}

unsafe fn popup(window: HWND, wp: WPARAM) {
    let popup = CreatePopupMenu();
    if popup.is_null() {
        return;
    }
    let mut p = POINT {
        x: wp as i16 as i32,
        y: (wp >> 16) as i16 as i32,
    };
    if (p.x == -1 && p.y == -1) || wp == 0 {
        GetCursorPos(&mut p);
    }
    AppendMenuW(popup, MF_STRING, OPEN, wide("&Open Kern").as_ptr());
    AppendMenuW(popup, MF_SEPARATOR, 0, ptr::null());
    AppendMenuW(popup, MF_STRING, EXIT, wide("E&xit").as_ptr());
    SetMenuDefaultItem(popup, OPEN as u32, 0);
    SetForegroundWindow(window);
    TrackPopupMenu(
        popup,
        TPM_RIGHTBUTTON | TPM_BOTTOMALIGN,
        p.x,
        p.y,
        0,
        window,
        ptr::null(),
    );
    PostMessageW(window, WM_NULL, 0, 0);
    DestroyMenu(popup);
}

/// Preflight every frame before destroying any. A cancelled Save As or
/// a document changed during a modal message loop cancels the entire exit.
pub(super) unsafe fn quit() {
    if EXITING.replace(true) {
        return;
    }
    let frames = windows();
    let mut accepted = Vec::new();
    let ready = frames.iter().copied().all(|frame| {
        if active(frame).is_none() || !close_group(frame, Closing::Shutdown) {
            return false;
        }
        accepted.push((
            frame,
            documents(frame)
                .into_iter()
                .map(|h| (h, stamp(h)))
                .collect::<Vec<_>>(),
        ));
        true
    });
    if ready
        && frames == windows()
        && accepted.iter().all(|(frame, tabs)| {
            documents(*frame)
                .into_iter()
                .eq(tabs.iter().map(|(h, _)| *h))
                && tabs
                    .iter()
                    .all(|(h, previous)| previous.is_some() && stamp(*h) == *previous)
        })
    {
        for frame in frames {
            DestroyWindow(frame);
        }
        // Without an icon, destroying the final frame already posts WM_QUIT.
        if windows().is_empty() && enabled() {
            stop();
            PostQuitMessage(0);
        }
    }
    EXITING.set(false);
}

unsafe extern "system" fn procedure(window: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        NOTIFY => match (lp as u32) & 0xffff {
            NIN_SELECT | KEY_SELECT | WM_LBUTTONUP => show(Vec::new()),
            WM_CONTEXTMENU | WM_RBUTTONUP => popup(window, wp),
            _ => {}
        },
        WM_COMMAND if wp == OPEN => show(Vec::new()),
        WM_COMMAND if wp == EXIT => quit(),
        WM_COPYDATA => return forward::receive(window, lp),
        forward::OPEN_PATHS => {
            if let Some(paths) = forward::next() {
                show(paths);
            }
        }
        WM_CLOSE => quit(),
        WM_QUERYENDSESSION => return 1,
        WM_ENDSESSION if wp != 0 => {
            stop();
            PostQuitMessage(0);
        }
        WM_TIMER if wp == RETRY => {
            if add_icon(window) {
                KillTimer(window, RETRY);
            }
        }
        _ if msg != 0 && msg == RESTART.get() => {
            if add_icon(window) {
                KillTimer(window, RETRY);
            } else {
                SetTimer(window, RETRY, 1500, None);
            }
        }
        _ => return DefWindowProcW(window, msg, wp, lp),
    }
    0
}
