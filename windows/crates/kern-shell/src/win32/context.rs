//! Native editing menu. Build and track it outside the host borrow, since
//! Windows runs a nested message loop for as long as the popup is active.
use super::{dispatch, mouse_position, wide, with_host, Event, Modifiers, MouseEvent, MouseKind};
use std::ptr;
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, POINT},
    Graphics::Gdi::{ClientToScreen, ScreenToClient},
    UI::{
        Input::KeyboardAndMouse::SetFocus,
        WindowsAndMessaging::{
            AppendMenuW, CheckMenuItem, CreatePopupMenu, DestroyMenu, EnableMenuItem, IsWindow,
            SendMessageW, TrackPopupMenu, HMENU, MF_BYCOMMAND, MF_CHECKED, MF_ENABLED, MF_GRAYED,
            MF_SEPARATOR, MF_STRING, MF_UNCHECKED, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_COMMAND,
        },
    },
};

/// The context menu and main menu use the same IDs, labels and dispatch.
pub(super) unsafe fn build() -> Option<HMENU> {
    let popup = CreatePopupMenu();
    if popup.is_null() {
        return None;
    }
    let mut section = 0;
    for item in crate::menu::MENUS.iter().flat_map(|(_, items)| *items) {
        let group = match item.id {
            201..=202 => 1,
            203..=206 | 214 => 2,
            207 => 3,
            301..=306 => 4,
            _ => continue,
        };
        if (section != 0
            && group != section
            && AppendMenuW(popup, MF_SEPARATOR, 0, ptr::null()) == 0)
            || AppendMenuW(popup, MF_STRING, item.id, wide(&item.label()).as_ptr()) == 0
        {
            DestroyMenu(popup);
            return None;
        }
        section = group;
    }
    Some(popup)
}

/// WM_INITMENUPOPUP also runs when the menu bar is used from the keyboard.
pub(super) unsafe fn refresh(hwnd: HWND, menu: HMENU) {
    let Some((field, modal, undo, redo, selection, source, reveal, sidebar, autosave, named)) =
        with_host(hwnd, |host| {
            let app = &host.app;
            let state = app.state();
            (
                app.find_focused(),
                app.modal_open(),
                state.can_undo(),
                state.can_redo(),
                !state.selection().is_collapsed(),
                state.index().is_source(),
                state.reveal_syntax(),
                app.config().heading_outline,
                app.config().autosave,
                app.path().is_some(),
            )
        })
    else {
        return;
    };
    for (id, checked) in [
        (501, source),
        (502, reveal && !source),
        (507, sidebar),
        (107, autosave),
    ] {
        CheckMenuItem(
            menu,
            id,
            MF_BYCOMMAND | if checked { MF_CHECKED } else { MF_UNCHECKED },
        );
        EnableMenuItem(
            menu,
            id,
            MF_BYCOMMAND | if modal { MF_GRAYED } else { MF_ENABLED },
        );
    }
    EnableMenuItem(
        menu,
        106,
        MF_BYCOMMAND
            | if modal || !named {
                MF_GRAYED
            } else {
                MF_ENABLED
            },
    );
    for id in (201..=207).chain([214]) {
        // EDIT owns its selection and private undo stack. Let the control
        // handle these commands while a search field has focus.
        let enabled = !modal
            && (field
                || match id {
                    201 => undo,
                    202 => redo,
                    203..=205 => selection,
                    _ => true,
                });
        EnableMenuItem(
            menu,
            id,
            MF_BYCOMMAND | if enabled { MF_ENABLED } else { MF_GRAYED },
        );
    }
    for id in 301..=306 {
        EnableMenuItem(
            menu,
            id,
            MF_BYCOMMAND
                | if modal || field {
                    MF_GRAYED
                } else {
                    MF_ENABLED
                },
        );
    }
}

pub(super) unsafe fn show(hwnd: HWND, packed: LPARAM) {
    let Some(Some((caret, width, height))) = with_host(hwnd, |host| {
        if host.app.modal_open() {
            return None;
        }
        host.last_double = None;
        let state = host.app.state();
        let caret = state
            .caret_rect()
            .map(|r| (r.x, r.bottom() - state.scroll()));
        Some((caret, state.width(), state.viewport_height()))
    }) else {
        return;
    };

    let mut point;
    if packed == -1 {
        // Menu key or Shift+F10. Keep the selection and anchor to the caret.
        let (x, y) = caret.unwrap_or((0.0, 0.0));
        point = POINT {
            x: x.clamp(0.0, width) as i32,
            y: y.clamp(0.0, height) as i32,
        };
        if ClientToScreen(hwnd, &mut point) == 0 {
            return;
        }
    } else {
        let (x, y) = mouse_position(packed);
        point = POINT {
            x: x as i32,
            y: y as i32,
        };
        let mut client = point;
        if ScreenToClient(hwnd, &mut client) == 0
            || !(0.0..width).contains(&(client.x as f32))
            || !(0.0..height).contains(&(client.y as f32))
        {
            return;
        }
        SetFocus(hwnd);
        dispatch(
            hwnd,
            Event::Mouse(MouseEvent {
                kind: MouseKind::Context,
                x: client.x as f32,
                y: client.y as f32,
                modifiers: Modifiers::NONE,
            }),
        );
    }
    let Some(menu) = build() else { return };
    let id = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_RIGHTBUTTON,
        point.x,
        point.y,
        0,
        hwnd,
        ptr::null(),
    );
    DestroyMenu(menu);
    if id > 0 && IsWindow(hwnd) != 0 {
        SendMessageW(hwnd, WM_COMMAND, id as usize, 0);
    }
}
