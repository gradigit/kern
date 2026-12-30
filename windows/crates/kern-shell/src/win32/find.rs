//! Standard single-line Windows edit controls own the caret, selection,
//! clipboard, IME and local undo in Find and Replace. The App still owns
//! the query and document edits. All calls that can deliver a nested window
//! message run outside with_host.

use super::{dispatch, key_from_vk, modifiers, shell_shortcut, wide, with_host, Event, GdiFont};
use crate::{FindField, ShellAction};
use kern_view::{Key, KeyEvent, Rect};
use std::ptr;
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Controls::{EM_GETSEL, EM_REPLACESEL, EM_SETLIMITTEXT, EM_SETSEL},
        Input::KeyboardAndMouse::{GetFocus, SetFocus},
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, GetDlgItem, GetParent, GetWindowTextLengthW,
            GetWindowTextW, IsWindow, SendMessageW, SetWindowPos, SetWindowTextW, ShowWindow,
            EN_CHANGE, EN_SETFOCUS, ES_AUTOHSCROLL, SWP_NOACTIVATE, SWP_NOZORDER, SWP_SHOWWINDOW,
            SW_HIDE, WM_CHAR, WM_COPY, WM_CUT, WM_KEYDOWN, WM_NCDESTROY, WM_PASTE, WM_SETFONT,
            WM_SYSCHAR, WM_SYSKEYDOWN, WM_UNDO, WS_BORDER, WS_CHILD, WS_TABSTOP,
        },
    },
};

pub(super) const QUERY: i32 = 1001;
pub(super) const REPLACE: i32 = 1002;
pub(super) const PREVIOUS: i32 = 1003;
pub(super) const NEXT: i32 = 1004;
pub(super) const CLOSE: i32 = 1005;
pub(super) const ONE: i32 = 1006;
pub(super) const ALL: i32 = 1007;
const ACTIONS: [(i32, &str); 5] = [
    (PREVIOUS, "Previous"),
    (NEXT, "Next"),
    (CLOSE, "Close"),
    (ONE, "Replace"),
    (ALL, "Replace all"),
];

pub(super) struct Fields {
    query: HWND,
    replace: HWND,
    labels: [HWND; 2],
    actions: [HWND; ACTIONS.len()],
    /// Space for the count between the query and the first button.
    pub(super) count_bounds: (i32, i32),
    // An EDIT only borrows its HFONT. Retain the old one through a DPI change
    // until both controls have received the new handle.
    font: GdiFont,
    geometry: Option<(Rect, bool)>,
}

struct Snapshot {
    rect: Rect,
    query: String,
    replace: String,
    show_replace: bool,
    focus: Option<FindField>,
    font: GdiFont,
}

impl Fields {
    unsafe fn new(parent: HWND, font: GdiFont) -> Option<Self> {
        use windows_sys::Win32::UI::Controls::{WC_BUTTONW, WC_EDITW, WC_STATICW};

        let create = |class, caption: &str, id: i32, style| {
            CreateWindowExW(
                0,
                class,
                wide(caption).as_ptr(),
                WS_CHILD | style,
                0,
                0,
                0,
                0,
                parent,
                id as _,
                GetModuleHandleW(ptr::null()),
                ptr::null(),
            )
        };
        // The Windows edit provider uses the immediately preceding static
        // label as its accessible name. Keep this order on every resize.
        const SS_CENTERIMAGE: u32 = 0x200;
        let edit = WS_BORDER | WS_TABSTOP | ES_AUTOHSCROLL as u32;
        let find_label = create(WC_STATICW, "Find", 1008, SS_CENTERIMAGE);
        let query = create(WC_EDITW, "", QUERY, edit);
        let replace_label = create(WC_STATICW, "Replace", 1009, SS_CENTERIMAGE);
        let replace = create(WC_EDITW, "", REPLACE, edit);
        let labels = [find_label, replace_label];
        let actions = ACTIONS.map(|(id, title)| create(WC_BUTTONW, title, id, 0));
        let children = || actions.into_iter().chain(labels).chain([query, replace]);
        if children().any(|h| h.is_null())
            || [query, replace]
                .into_iter()
                .any(|field| SetWindowSubclass(field, Some(edit_proc), 1, 0) == 0)
        {
            for child in children() {
                if !child.is_null() {
                    DestroyWindow(child);
                }
            }
            return None;
        }
        for field in [query, replace] {
            SendMessageW(field, EM_SETLIMITTEXT, 0, 0);
        }
        Some(Self {
            query,
            replace,
            labels,
            actions,
            count_bounds: (0, 0),
            font,
            geometry: None,
        })
    }

    pub(super) unsafe fn invalidate_colors(&self) {
        use windows_sys::Win32::Graphics::Gdi::InvalidateRect;
        for child in self.labels.into_iter().chain([self.query, self.replace]) {
            InvalidateRect(child, ptr::null(), 1);
        }
    }

    unsafe fn update(&mut self, hwnd: HWND, snapshot: Snapshot, activate: bool) {
        let controls = [self.query, self.replace];
        let geometry = (snapshot.rect, snapshot.show_replace);
        let focused = GetFocus();
        if self.geometry.is_none() || self.font.ui_handle() != snapshot.font.ui_handle() {
            for child in controls.into_iter().chain(self.labels).chain(self.actions) {
                SendMessageW(child, WM_SETFONT, snapshot.font.ui_handle() as usize, 1);
            }
            self.font = snapshot.font;
        }
        if self.geometry != Some(geometry) {
            let rect = snapshot.rect;
            let rows = if snapshot.show_replace { 2.0 } else { 1.0 };
            let height = ((rect.height - 8.0) / rows).max(1.0);
            let left =
                (self.font.ui_width("Replace") + 8. + (height * 0.28).ceil()).min(rect.width * 0.4);
            let button_width = (height * 8.2).ceil();
            let actions_visible = rect.width >= left + button_width + height * 9.0;
            let edge = rect.width - 8.0;
            let right = if actions_visible {
                edge - button_width
            } else {
                edge
            };
            let field_right = right - (height * 5.5).min(rect.width * 0.32);
            self.count_bounds = (
                (field_right + 4.).ceil() as i32,
                (right - 4.).floor() as i32,
            );
            let place = |child, x: f32, end: f32, row: usize| {
                if row == 1 && !snapshot.show_replace {
                    ShowWindow(child, SW_HIDE);
                    return;
                }
                SetWindowPos(
                    child,
                    ptr::null_mut(),
                    x.round() as i32,
                    (rect.y + 4.0 + row as f32 * height).round() as i32,
                    (end - x).round().max(1.0) as i32,
                    (height - 2.0).round().max(1.0) as i32,
                    SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW,
                );
            };
            for (row, label) in self.labels.into_iter().enumerate() {
                place(label, 8., left - 2., row);
            }
            place(self.query, left, field_right, 0);
            place(
                self.replace,
                left,
                if actions_visible { right - 4.0 } else { edge },
                1,
            );
            for (button, (from, to, row)) in self.actions.into_iter().zip([
                (0.0, 0.4, 0),
                (0.4, 0.68, 0),
                (0.68, 1.0, 0),
                (0.0, 0.42, 1),
                (0.42, 1.0, 1),
            ]) {
                if actions_visible {
                    place(
                        button,
                        right + from * button_width,
                        right + to * button_width - 2.0,
                        row,
                    );
                } else {
                    ShowWindow(button, SW_HIDE);
                }
            }
        }
        for (edit, value) in [
            (self.query, snapshot.query),
            (self.replace, snapshot.replace),
        ] {
            // Do not round-trip user input through WM_SETTEXT. That would
            // reset the native selection, undo buffer and in-progress IME.
            if text(edit) != value {
                SetWindowTextW(edit, wide(&value).as_ptr());
                let end = value.encode_utf16().count();
                SendMessageW(edit, EM_SETSEL, end, end as isize);
            }
        }
        // A passive refresh can run inside WM_KILLFOCUS, before the new
        // EDIT has sent EN_SETFOCUS or the button has delivered BN_CLICKED.
        // Redirecting focus at that point cancels the user's click.
        if let Some(field) = snapshot
            .focus
            .filter(|_| activate || self.geometry.is_none())
        {
            let edit = if field == FindField::Query {
                self.query
            } else {
                self.replace
            };
            if GetFocus() != edit {
                SetFocus(edit);
            }
            if activate {
                SendMessageW(edit, EM_SETSEL, 0, -1);
            }
        } else if activate && (controls.contains(&focused) || self.actions.contains(&focused)) {
            SetFocus(hwnd);
        }
        self.geometry = Some(geometry);
    }
}

/// Run after dispatch. Focus changes can re-enter here through WM_KILLFOCUS
/// and EN_SETFOCUS. The outer call owns the fields during that hand-off.
pub(super) unsafe fn sync(hwnd: HWND, activate: bool) {
    let Some(Some((fields, snapshot))) = with_host(hwnd, |host| {
        if host.updating_find || (host.app.find().is_none() && host.find_fields.is_none()) {
            return None;
        }
        let snapshot = host.app.find().and_then(|find| {
            let rect = host.app.find_rect()?;
            if host.app.modal_open() || rect.height < 10.0 || rect.width < 20.0 {
                return None;
            }
            Some(Snapshot {
                rect,
                query: find.query().to_owned(),
                replace: find.replace().to_owned(),
                show_replace: find.replace_visible(),
                focus: find.is_focused().then_some(find.field()),
                font: host.app.state().metrics().base().base().inner().gdi_font(),
            })
        });
        host.updating_find = true;
        Some((host.find_fields.take(), snapshot))
    }) else {
        return;
    };
    let fields = if let Some(snapshot) = snapshot {
        let mut fields = fields.or_else(|| Fields::new(hwnd, snapshot.font.clone()));
        if let Some(controls) = &mut fields {
            controls.update(hwnd, snapshot, activate);
        }
        fields
    } else {
        if let Some(fields) = fields {
            if [fields.query, fields.replace].contains(&GetFocus())
                || fields.actions.contains(&GetFocus())
            {
                SetFocus(hwnd);
            }
            for child in fields
                .actions
                .into_iter()
                .chain(fields.labels)
                .chain([fields.query, fields.replace])
            {
                DestroyWindow(child);
            }
        }
        None
    };
    with_host(hwnd, |host| {
        host.find_fields = fields;
        host.updating_find = false;
    });
}

unsafe fn text(edit: HWND) -> String {
    let mut units = vec![0; GetWindowTextLengthW(edit).max(0) as usize + 1];
    let copied = GetWindowTextW(edit, units.as_mut_ptr(), units.len() as i32);
    String::from_utf16_lossy(&units[..copied.max(0) as usize])
}

pub(super) unsafe fn notification(hwnd: HWND, command: WPARAM, sender: HWND) {
    let id = (command & 0xffff) as i32;
    if !(QUERY..=ALL).contains(&id)
        || GetDlgItem(hwnd, id) != sender
        || with_host(hwnd, |host| host.updating_find) != Some(false)
    {
        return;
    }
    if command >> 16 == 0 {
        let event = match id {
            PREVIOUS => Event::FindPrev,
            NEXT => Event::FindNext,
            CLOSE => Event::FindClose,
            ONE => Event::FindReplaceOne,
            ALL => Event::FindReplaceAll,
            _ => return,
        };
        dispatch(hwnd, event);
        // Return to the previous typing target only after a completed
        // click. Closing Find may already have destroyed these controls.
        if GetFocus() == sender && IsWindow(hwnd) != 0 {
            let target = with_host(hwnd, |host| {
                if !host.app.find_focused() {
                    return None;
                }
                let fields = host.find_fields.as_ref()?;
                Some(match host.app.find_field()? {
                    FindField::Query => fields.query,
                    FindField::Replace => fields.replace,
                })
            });
            SetFocus(target.flatten().unwrap_or(hwnd));
        }
        return;
    }
    if !matches!(id, QUERY | REPLACE) {
        return;
    }
    let field = if id == QUERY {
        FindField::Query
    } else {
        FindField::Replace
    };
    match (command >> 16) as u32 {
        EN_SETFOCUS => dispatch(hwnd, Event::FindFocus(field)),
        EN_CHANGE => {
            let value = text(sender);
            dispatch(
                hwnd,
                if id == QUERY {
                    Event::FindQueryChanged(value)
                } else {
                    Event::FindReplaceChanged(value)
                },
            );
        }
        _ => {}
    }
}

/// The menu bar targets the focused native control while it owns the keyboard.
pub(super) unsafe fn menu(hwnd: HWND, id: usize) -> bool {
    let edit = GetFocus();
    if edit.is_null() || ![GetDlgItem(hwnd, QUERY), GetDlgItem(hwnd, REPLACE)].contains(&edit) {
        return false;
    }
    let (message, end) = match id {
        201 | 202 => (WM_UNDO, 0),
        203 => (WM_CUT, 0),
        204 | 205 => (WM_COPY, 0),
        206 | 214 => (WM_PASTE, 0),
        207 => (EM_SETSEL, -1),
        _ => return false,
    };
    SendMessageW(edit, message, 0, end);
    true
}

/// Standard single-line EDIT controls can insert DEL on Ctrl+Backspace.
/// Use the field's UTF-16 selection and preserve native undo with EM_REPLACESEL.
pub(super) unsafe fn delete_word(edit: HWND, backwards: bool) {
    let (mut start, mut end) = (0u32, 0u32);
    SendMessageW(
        edit,
        EM_GETSEL,
        (&mut start as *mut u32) as usize,
        (&mut end as *mut u32) as isize,
    );
    if start == end {
        let value = text(edit);
        let (mut units, mut at) = (0, 0);
        for ch in value.chars() {
            if units >= start {
                break;
            }
            units += ch.len_utf16() as u32;
            at += ch.len_utf8();
        }
        if backwards {
            let prefix = value[..at].trim_end();
            let remaining = prefix.trim_end_matches(|ch: char| !ch.is_whitespace());
            start = remaining.encode_utf16().count() as u32;
        } else {
            let suffix = value[at..].trim_start();
            let remaining = suffix.trim_start_matches(|ch: char| !ch.is_whitespace());
            end = value[..value.len() - remaining.len()]
                .encode_utf16()
                .count() as u32;
        }
        if start == end {
            return;
        }
        SendMessageW(edit, EM_SETSEL, start as usize, end as isize);
    }
    SendMessageW(edit, EM_REPLACESEL, 1, wide("").as_ptr() as isize);
}

unsafe extern "system" fn edit_proc(
    edit: HWND,
    message: u32,
    wp: WPARAM,
    lp: LPARAM,
    subclass: usize,
    _: usize,
) -> LRESULT {
    if message == WM_NCDESTROY {
        RemoveWindowSubclass(edit, Some(edit_proc), subclass);
    }
    if message == WM_KEYDOWN || message == WM_SYSKEYDOWN {
        let modifiers = modifiers();
        if let Some(key) = key_from_vk(wp as u16, modifiers) {
            let event = KeyEvent { key, modifiers };
            if key == Key::Char('a') && modifiers.ctrl && !modifiers.alt {
                SendMessageW(edit, EM_SETSEL, 0, -1);
                return 0;
            }
            if matches!(key, Key::Backspace | Key::Delete) && modifiers.ctrl && !modifiers.alt {
                delete_word(edit, key == Key::Backspace);
                return 0;
            }
            let route = match shell_shortcut(event) {
                Some(ShellAction::PastePlain) => {
                    SendMessageW(edit, WM_PASTE, 0, 0);
                    return 0;
                }
                Some(
                    ShellAction::Copy
                    | ShellAction::CopyMarkdown
                    | ShellAction::Cut
                    | ShellAction::Paste,
                ) => false,
                Some(_) => true,
                None => {
                    matches!(key, Key::Enter | Key::Tab | Key::Escape)
                        || (modifiers.alt && !modifiers.ctrl && matches!(key, Key::Char('r' | 'a')))
                }
            };
            if route {
                let parent = GetParent(edit);
                if IsWindow(parent) != 0 {
                    dispatch(parent, Event::Key(event));
                }
                return 0;
            }
        }
    }
    // TranslateMessage also posts a character for the command keys.
    if (message == WM_CHAR && (matches!(wp, 9 | 13 | 27 | 127) || (wp == 8 && modifiers().ctrl)))
        || (message == WM_SYSCHAR && matches!(wp as u8, b'a' | b'A' | b'r' | b'R'))
    {
        return 0;
    }
    DefSubclassProc(edit, message, wp, lp)
}
