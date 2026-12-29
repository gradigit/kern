//! Native common-controls tab strip. Create it on demand so a single
//! document uses the entire client area and has no extra control cost.
use super::*;
use windows_sys::Win32::UI::Controls::{
    TCIF_TEXT, TCITEMW, TCM_DELETEALLITEMS, TCM_GETCURSEL, TCM_INSERTITEMW, TCM_SETCURSEL,
    TCM_SETITEMSIZE, TCM_SETITEMW, TCS_FIXEDWIDTH, TCS_FOCUSNEVER, TCS_TOOLTIPS, WC_TABCONTROLW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CheckMenuItem, EnableMenuItem, HMENU, MF_BYCOMMAND, MF_CHECKED, MF_ENABLED, MF_GRAYED,
    MF_UNCHECKED, SWP_SHOWWINDOW, WM_SETFONT,
};

const ADD: usize = 108;
const CLOSE: usize = 109;
const TAB_STRIP: usize = 700;
const FILE: &[(usize, &str, WindowCommand)] = &[
    (ADD, "New &Tab\tCtrl+T", WindowCommand::NewTab),
    (CLOSE, "&Close Tab\tCtrl+W", WindowCommand::CloseTab),
];
const FIND_ITEMS: &[(usize, &str, WindowCommand)] = &[
    (
        210,
        "Find &Next\tF3",
        WindowCommand::Find(crate::desktop::FindCommand::Next),
    ),
    (
        211,
        "Find Pre&vious\tShift+F3",
        WindowCommand::Find(crate::desktop::FindCommand::Previous),
    ),
    (
        212,
        "Find Next &Selected\tCtrl+F3",
        WindowCommand::Find(crate::desktop::FindCommand::NextSelection),
    ),
    (
        213,
        "Find P&revious Selected\tCtrl+Shift+F3",
        WindowCommand::Find(crate::desktop::FindCommand::PreviousSelection),
    ),
];
const PATH_ITEMS: &[(usize, &str, WindowCommand)] = &[
    (
        110,
        "Copy Full &Path\tCtrl+Shift+L",
        WindowCommand::CopyPath,
    ),
    (
        111,
        "Open Containing &Folder\tCtrl+Shift+D",
        WindowCommand::OpenFolder,
    ),
    (
        112,
        "Show in &Explorer\tCtrl+Shift+E",
        WindowCommand::RevealFile,
    ),
];
const WINDOW_MENU: &[(usize, &str, WindowCommand)] = &[
    (606, "&Minimize", WindowCommand::Minimize),
    (607, "Ma&ximize or Restore", WindowCommand::Maximize),
    (608, "&Close Window\tAlt+F4", WindowCommand::CloseWindow),
    (601, "&Next Tab\tCtrl+Tab", WindowCommand::Next),
    (
        602,
        "&Previous Tab\tCtrl+Shift+Tab",
        WindowCommand::Previous,
    ),
    (603, "Move Tab to New &Window", WindowCommand::Detach),
    (
        604,
        "Close &Other Tabs\tCtrl+Shift+W",
        WindowCommand::CloseOthers,
    ),
    (605, "&Full Screen\tF11", WindowCommand::FullScreen),
];

pub(super) fn action(id: usize) -> Option<WindowCommand> {
    if (611..=619).contains(&id) {
        return Some(WindowCommand::Select(id - 611));
    }
    FILE.iter()
        .chain(WINDOW_MENU)
        .chain(PATH_ITEMS)
        .chain(FIND_ITEMS)
        .find(|item| item.0 == id)
        .map(|item| item.2)
}

pub(in crate::win32) unsafe fn add_find_items(menu: HMENU) -> bool {
    FIND_ITEMS
        .iter()
        .all(|(id, label, _)| AppendMenuW(menu, MF_STRING, *id, wide(label).as_ptr()) != 0)
}

pub(in crate::win32) unsafe fn add_file_items(menu: HMENU) -> bool {
    FILE.iter()
        .all(|(id, label, _)| AppendMenuW(menu, MF_STRING, *id, wide(label).as_ptr()) != 0)
}

pub(in crate::win32) unsafe fn add_path_items(menu: HMENU) -> bool {
    AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null()) != 0
        && PATH_ITEMS
            .iter()
            .all(|(id, label, _)| AppendMenuW(menu, MF_STRING, *id, wide(label).as_ptr()) != 0)
}

pub(in crate::win32) unsafe fn add_window_menu(bar: HMENU) -> bool {
    let popup = CreatePopupMenu();
    if popup.is_null() {
        return false;
    }
    if AppendMenuW(bar, MF_POPUP, popup as usize, wide("&Window").as_ptr()) == 0 {
        DestroyMenu(popup);
        return false;
    }
    for (id, label, _) in WINDOW_MENU {
        if AppendMenuW(popup, MF_STRING, *id, wide(label).as_ptr()) == 0 {
            return false;
        }
    }
    if AppendMenuW(popup, MF_SEPARATOR, 0, ptr::null()) == 0 {
        return false;
    }
    for i in 1..=9 {
        let label = wide(&format!("Tab &{i}\tCtrl+{i}"));
        if AppendMenuW(popup, MF_STRING, 610 + i, label.as_ptr()) == 0 {
            return false;
        }
    }
    true
}

pub(super) unsafe fn menu_state(window: HWND, popup: HMENU) {
    let Some((count, current, full)) = with_frame(window, |f| {
        (f.group.items.len(), f.group.position(), f.normal.is_some())
    }) else {
        return;
    };
    let enable = |id, yes| {
        EnableMenuItem(
            popup,
            id,
            MF_BYCOMMAND | if yes { MF_ENABLED } else { MF_GRAYED },
        );
    };
    let check = |id, yes| {
        CheckMenuItem(
            popup,
            id,
            MF_BYCOMMAND | if yes { MF_CHECKED } else { MF_UNCHECKED },
        );
    };
    for id in 601..=604 {
        enable(id, count > 1);
    }
    check(605, full);
    enable(607, !full);
    let named = active(window)
        .and_then(|editor| with_host(editor, |h| h.app.path().is_some()))
        .unwrap_or(false);
    for (id, _, _) in PATH_ITEMS {
        enable(*id as u32, named);
    }
    for i in 0..9 {
        enable(611 + i as u32, i < count);
        check(611 + i as u32, i == current);
    }
}

pub(super) struct Strip {
    controls: [HWND; 3],
    font: Option<GdiFont>,
}

unsafe fn create_controls(window: HWND) -> Option<Strip> {
    let instance = GetModuleHandleW(ptr::null());
    let mut controls = [ptr::null_mut(); 3];
    let button = wide("BUTTON");
    for (i, (class, style, id, title)) in [
        (
            WC_TABCONTROLW,
            TCS_FIXEDWIDTH | TCS_FOCUSNEVER | TCS_TOOLTIPS,
            TAB_STRIP,
            "Documents",
        ),
        (button.as_ptr(), 0, ADD, "+"),
        (button.as_ptr(), 0, CLOSE, "×"),
    ]
    .into_iter()
    .enumerate()
    {
        let control = CreateWindowExW(
            0,
            class,
            wide(title).as_ptr(),
            style | WS_CHILD | WS_CLIPSIBLINGS,
            0,
            0,
            0,
            0,
            window,
            id as HMENU,
            instance,
            ptr::null(),
        );
        if control.is_null() {
            for &h in &controls[..i] {
                DestroyWindow(h);
            }
            return None;
        }
        controls[i] = control;
    }
    Some(Strip {
        controls,
        font: None,
    })
}

unsafe fn controls(window: HWND) -> Option<[HWND; 3]> {
    with_frame(window, |f| f.strip.as_ref().map(|s| s.controls)).flatten()
}

pub(super) unsafe fn is_control(window: HWND, hwnd: HWND) -> bool {
    controls(window).is_some_and(|c| c[0] == hwnd)
}

pub(super) unsafe fn selected(tabs: HWND) -> Option<usize> {
    usize::try_from(SendMessageW(tabs, TCM_GETCURSEL, 0, 0)).ok()
}

pub(super) unsafe fn select(window: HWND) {
    if let Some([tabs, ..]) = controls(window) {
        if let Some(at) = with_frame(window, |f| f.group.position()) {
            SendMessageW(tabs, TCM_SETCURSEL, at, 0);
        }
    }
}

unsafe fn write(tabs: HWND, index: usize, title: &str, append: bool) {
    let mut label = wide(title.strip_suffix(" - Kern").unwrap_or(title));
    let item = TCITEMW {
        mask: TCIF_TEXT,
        pszText: label.as_mut_ptr(),
        ..TCITEMW::default()
    };
    let msg = if append {
        TCM_INSERTITEMW
    } else {
        TCM_SETITEMW
    };
    SendMessageW(tabs, msg, index, (&item as *const TCITEMW) as isize);
}

pub(super) unsafe fn retitle(window: HWND, editor: HWND, title: &str) {
    let Some([tabs, ..]) = controls(window) else {
        return;
    };
    if let Some(i) =
        with_frame(window, |f| f.group.items.iter().position(|&h| h == editor)).flatten()
    {
        write(tabs, i, title, false);
    }
}

pub(super) unsafe fn sync(window: HWND) {
    let editors = documents(window);
    if editors.len() < 2 {
        if let Some(strip) = with_frame(window, |f| f.strip.take()).flatten() {
            for control in strip.controls {
                DestroyWindow(control);
            }
        }
        return;
    }
    if controls(window).is_none() {
        let strip = create_controls(window);
        with_frame(window, |f| f.strip = strip);
    }
    let Some(all) = controls(window) else {
        return;
    };
    let dpi = GetDpiForWindow(window);
    let needs_font = with_frame(window, |f| {
        f.strip
            .as_ref()
            .and_then(|s| s.font.as_ref())
            .map(GdiFont::dpi)
    }) != Some(Some(dpi));
    if needs_font {
        if let Some(font) = GdiFont::new_at(window, 14.) {
            for control in all {
                SendMessageW(control, WM_SETFONT, font.ui_handle() as usize, 0);
            }
            with_frame(window, |f| {
                if let Some(strip) = &mut f.strip {
                    strip.font = Some(font);
                }
            });
        }
    }
    SendMessageW(all[0], TCM_DELETEALLITEMS, 0, 0);
    for (i, editor) in editors.into_iter().enumerate() {
        if let Some(title) = with_host(editor, |h| h.app.title()) {
            write(all[0], i, &title, true);
        }
    }
    select(window);
}

pub(super) unsafe fn layout(window: HWND, width: i32, height: i32) -> i32 {
    let Some([tabs, add, close]) = controls(window) else {
        return 0;
    };
    let scale = |pixels| crate::paint::scale_for_dpi(pixels, GetDpiForWindow(window));
    let bar = scale(34).min(height.max(0));
    let button = scale(32).min(width / 4);
    let area = (width - button * 2).max(0);
    let count = with_frame(window, |f| f.group.items.len())
        .unwrap_or(1)
        .max(1) as i32;
    let tab = (area / count - 2).clamp(scale(94), scale(230));
    let size = (tab & 0xffff) | ((bar - scale(6)).max(1) << 16);
    SendMessageW(tabs, TCM_SETITEMSIZE, 0, size as isize);
    for (control, x, w) in [
        (tabs, 0, area),
        (add, area, button),
        (close, area + button, button),
    ] {
        SetWindowPos(
            control,
            ptr::null_mut(),
            x,
            0,
            w,
            bar,
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
    bar
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_commands_never_shadow_an_editor_command() {
        let mut ids = std::collections::HashSet::new();
        for (id, _, expected) in FILE
            .iter()
            .chain(WINDOW_MENU)
            .chain(PATH_ITEMS)
            .chain(FIND_ITEMS)
        {
            assert!(ids.insert(*id));
            assert_eq!(action(*id), Some(*expected));
        }
        for (name, items) in crate::menu::MENUS {
            for item in *items {
                assert!(action(item.id).is_none(), "{name} {}", item.id);
            }
        }
    }
}
