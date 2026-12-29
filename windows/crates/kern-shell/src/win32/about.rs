//! Native Help menu and version information. Use the same Cargo version
//! as the executable resource, including for the portable application.
use super::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DialogBoxParamW, EndDialog, SetDlgItemTextW, HMENU, WM_INITDIALOG,
};

pub(super) unsafe fn add_help_menu(bar: HMENU) -> bool {
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return false;
    }
    if AppendMenuW(
        menu,
        MF_STRING,
        crate::menu::ABOUT,
        wide("&About Kern").as_ptr(),
    ) == 0
        || AppendMenuW(bar, MF_POPUP, menu as usize, wide("&Help").as_ptr()) == 0
    {
        DestroyMenu(menu);
        return false;
    }
    true
}

pub(super) unsafe fn show(window: HWND) {
    if DialogBoxParamW(
        GetModuleHandleW(ptr::null()),
        221usize as *const u16,
        window,
        Some(dialog),
        0,
    ) == -1
    {
        message_box(window, concat!("Kern ", env!("CARGO_PKG_VERSION")));
    }
}

unsafe extern "system" fn dialog(window: HWND, msg: u32, wp: WPARAM, _: LPARAM) -> isize {
    match msg {
        WM_INITDIALOG => {
            let version = format!(
                "Kern {} for Windows ({})",
                env!("CARGO_PKG_VERSION"),
                if cfg!(target_arch = "x86_64") {
                    "x64"
                } else {
                    std::env::consts::ARCH
                }
            );
            SetDlgItemTextW(window, 2801, wide(&version).as_ptr());
        }
        WM_COMMAND if matches!(wp as u16, 1 | 2) => {
            EndDialog(window, 1);
        }
        WM_CLOSE => {
            EndDialog(window, 0);
        }
        _ => return 0,
    }
    1
}
