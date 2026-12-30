//! One virtual list per frame. The active document supplies row text.
//! No HWND calls that can send notifications while a Frame or Host is borrowed.
use super::*;
use crate::gdi::colorref;
use windows_sys::Win32::UI::{
    Controls::*,
    Input::KeyboardAndMouse::GetFocus,
    WindowsAndMessaging::{HMENU, IDC_SIZEWE, SWP_SHOWWINDOW, WM_SETFONT, WS_TABSTOP},
};

const LIST: usize = 701;
const HEADER: usize = 702;
const DEFAULT_WIDTH: i32 = 240;

pub(super) struct Sidebar {
    list: HWND,
    header: HWND,
    font: GdiFont,
    palette: Palette,
    divider: RECT,
    restoring: bool,
}

unsafe fn controls(window: HWND) -> Option<(HWND, HWND)> {
    with_frame(window, |f| f.sidebar.as_ref().map(|s| (s.list, s.header))).flatten()
}

pub(super) unsafe fn is_list(window: HWND, control: HWND) -> bool {
    controls(window).is_some_and(|(list, _)| list == control)
}

unsafe fn create_controls(window: HWND, font: GdiFont, palette: Palette) -> Option<Sidebar> {
    let create = |class, title: &str, style, id: usize| {
        CreateWindowExW(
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
            GetModuleHandleW(ptr::null()),
            ptr::null(),
        )
    };
    // A list view's native accessibility provider uses its preceding
    // static label. Keep the caption immediately before it in tab order.
    // SS_CENTERIMAGE vertically centers the single-line caption.
    let header = create(WC_STATICW, "   Headings", 0x200, HEADER);
    if header.is_null() {
        return None;
    }
    let list = create(
        WC_LISTVIEWW,
        "Headings",
        LVS_REPORT
            | LVS_OWNERDATA
            | LVS_SINGLESEL
            | LVS_SHOWSELALWAYS
            | LVS_NOCOLUMNHEADER
            | WS_TABSTOP,
        LIST,
    );
    if list.is_null() {
        DestroyWindow(header);
        return None;
    }
    let flags = LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER | LVS_EX_LABELTIP;
    SendMessageW(
        list,
        LVM_SETEXTENDEDLISTVIEWSTYLE,
        flags as usize,
        flags as isize,
    );
    let mut name = wide("Heading");
    let column = LVCOLUMNW {
        mask: LVCF_TEXT | LVCF_WIDTH,
        pszText: name.as_mut_ptr(),
        cx: 1,
        ..Default::default()
    };
    if SendMessageW(list, LVM_INSERTCOLUMNW, 0, &column as *const _ as isize) == -1 {
        DestroyWindow(header);
        DestroyWindow(list);
        return None;
    }
    Some(Sidebar {
        list,
        header,
        font,
        palette,
        divider: RECT::default(),
        restoring: false,
    })
}

pub(in crate::win32) unsafe fn changed(editor: HWND) {
    let window = owner(editor);
    if window != editor && active(window) == Some(editor) && sync(window, editor, false) {
        super::layout(window);
    }
}

// Called on tab changes and after editor dispatch. Only transitions between
// hidden and visible (or a new DPI) can affect the editor's wrapping width.
pub(super) unsafe fn sync(window: HWND, editor: HWND, force: bool) -> bool {
    let Some((dirty, changed, rows, before, selected, palette, dpi)) = with_host(editor, |h| {
        let before = h.headings.selected_row();
        let dirty = h.app.sync_headings(&mut h.headings);
        (
            dirty,
            h.headings.changed_rows(),
            h.headings.len(),
            before,
            h.headings.selected_row(),
            h.palette,
            h.app.dpi(),
        )
    }) else {
        return false;
    };
    if rows == 0 {
        if let Some(s) = with_frame(window, |f| f.sidebar.take()).flatten() {
            if GetFocus() == s.list {
                SetFocus(editor);
            }
            DestroyWindow(s.list);
            DestroyWindow(s.header);
            return true;
        }
        return false;
    }
    let prev = with_frame(window, |f| {
        f.sidebar.as_ref().map(|s| (s.palette, s.font.dpi()))
    })
    .flatten();
    let dpi_changed = prev.is_none_or(|(_, old)| old != dpi);
    let theme_changed = prev.is_none_or(|(old, _)| old != palette);
    if !dirty && !force && !dpi_changed && !theme_changed {
        return false;
    }
    if !force && !dpi_changed && !theme_changed {
        if let Some(rows) = changed {
            if let Some((list, _)) = controls(window) {
                if before != selected {
                    restoring(window, || set_selected(list, selected));
                }
                if !rows.is_empty() {
                    SendMessageW(list, LVM_REDRAWITEMS, rows.start, (rows.end - 1) as isize);
                }
            }
            return false;
        }
    }
    if dpi_changed {
        let Some(font) = with_host(editor, |h| {
            h.app.state().metrics().base().base().inner().gdi_font()
        }) else {
            return false;
        };
        if prev.is_none() {
            let new = create_controls(window, font.clone(), palette);
            with_frame(window, |f| f.sidebar = new);
        }
        let Some((list, header)) = controls(window) else {
            return false;
        };
        SendMessageW(list, WM_SETFONT, font.ui_handle() as usize, 0);
        SendMessageW(header, WM_SETFONT, font.ui_bold_handle() as usize, 0);
        with_frame(window, |f| {
            if let Some(s) = &mut f.sidebar {
                s.font = font;
            }
        });
    }
    let Some((list, header)) = controls(window) else {
        return false;
    };
    if theme_changed {
        with_frame(window, |f| {
            if let Some(s) = &mut f.sidebar {
                s.palette = palette;
            }
        });
        for (msg, col) in [
            (LVM_SETBKCOLOR, palette.find_bar),
            (LVM_SETTEXTBKCOLOR, palette.find_bar),
            (LVM_SETTEXTCOLOR, palette.text),
        ] {
            SendMessageW(list, msg, 0, colorref(col) as isize);
        }
    }
    if dirty || force {
        restoring(window, || {
            SendMessageW(list, LVM_SETITEMCOUNT, rows, LVSICF_NOSCROLL as isize);
            if force || before != selected {
                set_selected(list, selected);
            }
            if force {
                SendMessageW(list, LVM_ENSUREVISIBLE, selected.unwrap_or(0), 0);
            }
        });
        // Scrollbar visibility can change with the number of rows.
        if !dpi_changed {
            fit_column(list);
        }
    }
    InvalidateRect(header, ptr::null(), 1);
    InvalidateRect(list, ptr::null(), 0);
    dpi_changed
}

pub(super) unsafe fn color(editor: HWND, dc: HDC) -> LRESULT {
    with_host(editor, |h| {
        SetTextColor(dc, colorref(h.palette.text));
        SetBkColor(dc, colorref(h.palette.find_bar));
        h.brushes.panel() as LRESULT
    })
    .unwrap_or(0)
}

unsafe fn fit_column(list: HWND) {
    let mut client = RECT::default();
    GetClientRect(list, &mut client);
    SendMessageW(list, LVM_SETCOLUMNWIDTH, 0, client.right.max(1) as isize);
}

pub(super) unsafe fn layout(window: HWND, width: i32, top: i32, bottom: i32) -> i32 {
    let Some((list, header)) = controls(window) else {
        return 0;
    };
    let dpi = GetDpiForWindow(window).max(96) as i32;
    let scale = |v: i32| (v * dpi + 48) / 96;
    let requested = with_frame(window, |f| f.sidebar_width)
        .flatten()
        .unwrap_or(DEFAULT_WIDTH);
    let left = scale(requested).min((width / 2).max(0));
    let right = (left - scale(4)).max(0);
    let height = (bottom - top).max(0);
    let h = scale(36).min(height);
    let flags = SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW;
    with_frame(window, |f| {
        if let Some(s) = &mut f.sidebar {
            s.divider = RECT {
                left: right,
                top,
                right: left,
                bottom,
            };
        }
    });
    SetWindowPos(header, ptr::null_mut(), 0, top, right, h, flags);
    SetWindowPos(list, ptr::null_mut(), 0, top + h, right, height - h, flags);
    fit_column(list);
    left
}

unsafe fn on_splitter(window: HWND, x: i32, y: i32) -> bool {
    with_frame(window, |f| {
        f.sidebar.as_ref().is_some_and(|s| {
            let r = s.divider;
            x >= r.left && x < r.right && y >= r.top && y < r.bottom
        })
    }) == Some(true)
}

pub(super) unsafe fn cursor(window: HWND) -> bool {
    let mut p = POINT::default();
    if GetCursorPos(&mut p) != 0
        && ScreenToClient(window, &mut p) != 0
        && on_splitter(window, p.x, p.y)
    {
        SetCursor(LoadCursorW(ptr::null_mut(), IDC_SIZEWE));
        return true;
    }
    false
}

pub(super) unsafe fn mouse(window: HWND, msg: u32, x: i32, y: i32) -> bool {
    match msg {
        WM_LBUTTONDOWN if on_splitter(window, x, y) => {
            SetCapture(window);
        }
        WM_LBUTTONUP if GetCapture() == window => {
            ReleaseCapture();
        }
        WM_MOUSEMOVE if GetCapture() == window => {
            let dpi = GetDpiForWindow(window).max(96) as i32;
            let mut r = RECT::default();
            GetClientRect(window, &mut r);
            let value = (x.min(r.right / 2) * 96 / dpi).max(120);
            let changed = with_frame(window, |f| f.sidebar_width.replace(value) != Some(value));
            if changed == Some(true) {
                super::layout(window);
            }
        }
        _ => return false,
    }
    true
}

/// Sending list messages can synchronously enter the frame procedure.
/// Keep the distinction between restoring state and choosing a heading
/// without holding a mutable frame reference over the native call.
unsafe fn restoring(window: HWND, update: impl FnOnce()) {
    let was = with_frame(window, |f| {
        f.sidebar
            .as_mut()
            .map(|s| std::mem::replace(&mut s.restoring, true))
    })
    .flatten();
    if let Some(was) = was {
        update();
        with_frame(window, |f| {
            if let Some(s) = &mut f.sidebar {
                s.restoring = was;
            }
        });
    }
}

unsafe fn set_selected(list: HWND, row: Option<usize>) {
    let state = LVITEMW {
        state: if row.is_some() {
            LVIS_SELECTED | LVIS_FOCUSED
        } else {
            0
        },
        stateMask: LVIS_SELECTED | LVIS_FOCUSED,
        ..Default::default()
    };
    SendMessageW(
        list,
        LVM_SETITEMSTATE,
        row.unwrap_or(usize::MAX),
        &state as *const _ as isize,
    );
}

/// Keyboard browsing previews a row until Enter. Let the native list handle
/// its own navigation, including page size, without jumping the editor.
pub(super) unsafe fn browse(window: HWND, message: &MSG) -> bool {
    if !is_list(window, message.hwnd) {
        return false;
    }
    restoring(window, || {
        TranslateMessage(message);
        DispatchMessageW(message);
    });
    true
}

pub(super) unsafe fn cycle(window: HWND, editor: HWND) {
    if with_host(editor, |h| h.app.modal_open()) != Some(false) {
        return;
    }
    if let Some((list, _)) = controls(window) {
        if GetFocus() != list {
            restoring(window, || {
                SetFocus(list);
                if SendMessageW(list, LVM_GETNEXTITEM, usize::MAX, LVNI_FOCUSED as isize) == -1 {
                    let row = SendMessageW(list, LVM_GETTOPINDEX, 0, 0);
                    set_selected(list, Some(row as usize));
                }
            });
            return;
        }
    }
    SetFocus(editor);
}

unsafe fn item(editor: HWND, row: i32) -> Option<crate::outline::OutlineItem> {
    let row = usize::try_from(row).ok()?;
    with_host(editor, |h| h.headings.item(h.app.state(), row)).flatten()
}

unsafe fn choose(editor: HWND, row: i32) -> Option<usize> {
    let row = usize::try_from(row).ok()?;
    with_host(editor, |h| {
        h.headings
            .choose(h.app.state(), row)
            .map(|item| item.source)
    })
    .flatten()
}

pub(super) unsafe fn notify(window: HWND, editor: HWND, hdr: NMHDR, lp: LPARAM) -> LRESULT {
    match hdr.code {
        LVN_GETDISPINFOW => {
            let request = &mut (*(lp as *mut NMLVDISPINFOW)).item;
            if request.mask & LVIF_TEXT != 0 && !request.pszText.is_null() && request.cchTextMax > 0
            {
                let out =
                    std::slice::from_raw_parts_mut(request.pszText, request.cchTextMax as usize);
                let mut used = 0;
                if let Some(row) = item(editor, request.iItem) {
                    let indent =
                        std::iter::repeat_n('\u{2003}', usize::from(row.level.saturating_sub(1)));
                    for ch in std::iter::once(' ').chain(indent).chain(row.text.chars()) {
                        if used + ch.len_utf16() >= out.len() {
                            break;
                        }
                        used += ch.encode_utf16(&mut out[used..]).len();
                    }
                }
                out[used] = 0;
            }
        }
        LVN_ITEMCHANGED | LVN_ODSTATECHANGED => {
            let (row, before, after) = if hdr.code == LVN_ITEMCHANGED {
                let change = &*(lp as *const NMLISTVIEW);
                if change.uChanged & LVIF_STATE == 0 {
                    return 0;
                }
                (change.iItem, change.uOldState, change.uNewState)
            } else {
                // The virtual list is single-select.
                let change = &*(lp as *const NMLVODSTATECHANGE);
                (change.iFrom, change.uOldState, change.uNewState)
            };
            if (before ^ after) & LVIS_SELECTED != 0
                && with_frame(window, |f| f.sidebar.as_ref().is_some_and(|s| !s.restoring))
                    == Some(true)
            {
                if after & LVIS_SELECTED == 0 {
                    with_host(editor, |h| h.headings.deselect());
                } else if let Some(source) = choose(editor, row) {
                    dispatch(editor, Event::GoToHeading(source));
                }
            }
        }
        NM_CLICK | NM_RETURN => {
            let row = if hdr.code == NM_CLICK {
                (*(lp as *const NMITEMACTIVATE)).iItem
            } else {
                SendMessageW(
                    hdr.hwndFrom,
                    LVM_GETNEXTITEM,
                    usize::MAX,
                    LVNI_FOCUSED as isize,
                ) as i32
            };
            if let Some(source) = choose(editor, row) {
                SetFocus(editor);
                dispatch(editor, Event::GoToHeading(source));
            }
        }
        NM_KILLFOCUS => {
            // Discard keyboard previews on Escape, F6 and click-away. A
            // leftover selection could make a later UIA Select a no-op.
            if let Some(selected) = with_host(editor, |h| h.headings.selected_row()) {
                let current = SendMessageW(
                    hdr.hwndFrom,
                    LVM_GETNEXTITEM,
                    usize::MAX,
                    LVNI_SELECTED as isize,
                );
                if usize::try_from(current).ok() != selected {
                    restoring(window, || set_selected(hdr.hwndFrom, selected));
                }
            }
        }
        LVN_KEYDOWN => {
            if (*(lp as *const NMLVKEYDOWN)).wVKey == VK_ESCAPE {
                SetFocus(editor);
            }
        }
        NM_CUSTOMDRAW => {
            let draw = &mut (*(lp as *mut NMLVCUSTOMDRAW)).nmcd;
            match draw.dwDrawStage {
                CDDS_PREPAINT => return CDRF_NOTIFYITEMDRAW as isize,
                CDDS_ITEMPREPAINT => {
                    let level =
                        with_host(editor, |h| h.headings.level(h.app.state(), draw.dwItemSpec))
                            .flatten();
                    if matches!(level, Some(1 | 2)) {
                        if let Some(font) = with_frame(window, |f| {
                            f.sidebar.as_ref().map(|s| s.font.ui_bold_handle())
                        })
                        .flatten()
                        {
                            SelectObject(draw.hdc, font);
                            return CDRF_NEWFONT as isize;
                        }
                    }
                }
                _ => {}
            }
        }
        _ => {}
    }
    0
}
