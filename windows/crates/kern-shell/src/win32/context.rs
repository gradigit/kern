//! Native editing menu. Build and track it outside the host borrow, since
//! Windows runs a nested message loop for as long as the popup is active.
use super::{dispatch, mouse_position, wide, with_host, Event, Modifiers, MouseEvent, MouseKind};
use std::{ptr, sync::Arc, time::Instant};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, POINT},
    Graphics::Gdi::{ClientToScreen, ScreenToClient},
    UI::{
        Input::KeyboardAndMouse::{GetFocus, SetFocus},
        WindowsAndMessaging::{
            AppendMenuW, CheckMenuItem, CreatePopupMenu, DestroyMenu, EnableMenuItem, IsWindow,
            KillTimer, SendMessageW, SetTimer, TrackPopupMenu, HMENU, MF_BYCOMMAND, MF_CHECKED,
            MF_ENABLED, MF_GRAYED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, TPM_RETURNCMD,
            TPM_RIGHTBUTTON, WM_COMMAND,
        },
    },
};

use crate::app::spelling::Issue;

pub(super) const SUGGESTION: usize = 5100;
pub(super) const COPY_CODE: usize = 5099;

/// The context menu and main menu use the same IDs, labels and dispatch.
/// A correction is local to this popup and never becomes a global command.
pub(super) unsafe fn build(issue: Option<&Issue>, language: Option<&str>) -> Option<HMENU> {
    let popup = CreatePopupMenu();
    if popup.is_null() {
        return None;
    }
    if let Some(language) = language {
        let mut label = "Copy code".to_owned();
        if !language.is_empty() {
            label.push_str(" — ");
            label.push_str(&language.replace('&', "&&"));
        }
        if AppendMenuW(popup, MF_STRING, COPY_CODE, wide(&label).as_ptr()) == 0 {
            DestroyMenu(popup);
            return None;
        }
    }
    if let Some(issue) = issue {
        if issue.choices.is_empty()
            && AppendMenuW(
                popup,
                MF_STRING | MF_GRAYED,
                SUGGESTION,
                wide("No spelling suggestions").as_ptr(),
            ) == 0
        {
            DestroyMenu(popup);
            return None;
        }
        for (i, s) in issue.choices.iter().enumerate() {
            let label = if s.is_empty() {
                "Remove word".to_owned()
            } else {
                s.replace('&', "&&")
            };
            if AppendMenuW(popup, MF_STRING, SUGGESTION + i, wide(&label).as_ptr()) == 0 {
                DestroyMenu(popup);
                return None;
            }
        }
    }
    let mut section = if issue.is_some() || language.is_some() {
        5
    } else {
        0
    };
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
    let mut mouse = None;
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
        mouse = Some((client.x as f32, client.y as f32));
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
    if let Some(menu) = begin(hwnd, mouse, point) {
        track(hwnd, menu);
    }
}

pub(super) const TIMER: usize = 0x5351;
const WAIT_MS: u32 = 500;
type Picks = Vec<crate::app::Correction>;
type Mouse = Option<(f32, f32)>;

pub(super) struct Popup {
    pub point: POINT,
    pub issue: Option<Issue>,
    pub choices: Picks,
    pub code: Option<(crate::CodeTarget, String)>,
}

impl Popup {
    // Freeze the word and revision before tracking. The modal loop may
    // deliver file changes, keyboard input or accessibility requests.
    fn new(point: POINT, host: &super::Host, issue: Option<Issue>, mouse: Mouse) -> Self {
        let code = match mouse {
            Some((x, y)) => host.app.code_at_point(x, y),
            None => host.app.caret_code(),
        }
        .map(|target| (target, host.app.code_language(target).unwrap_or_default()));
        let choices = issue
            .as_ref()
            .map(|i| {
                (0..i.choices.len())
                    .filter_map(|n| host.app.correction(i, n))
                    .collect()
            })
            .unwrap_or_default();
        Self {
            point,
            issue,
            choices,
            code,
        }
    }
}

pub(super) struct Pending {
    answer: Arc<super::spelling::MenuReply>,
    key: crate::app::spelling::Key,
    selection: kern_view::Selection,
    point: POINT,
    mouse: Mouse,
    issue: Issue,
    started: Instant,
}

pub(super) unsafe fn cancel(hwnd: HWND) {
    if with_host(hwnd, |host| host.pending_menu.take())
        .flatten()
        .is_some()
    {
        KillTimer(hwnd, TIMER);
    }
}

pub(super) unsafe fn begin(hwnd: HWND, mouse: Mouse, point: POINT) -> Option<Popup> {
    cancel(hwnd);
    with_host(hwnd, |host| {
        let hit = host.spelling.at(&host.app, mouse);
        if let Some(issue) = hit {
            if let Some(answer) = host.spelling.suggest(hwnd, issue) {
                // Never make the normal edit commands wait indefinitely
                // for a third-party dictionary. A timer gives them a fallback.
                if SetTimer(hwnd, TIMER, WAIT_MS, None) != 0 {
                    host.pending_menu = Some(Pending {
                        answer,
                        key: host.app.spelling_key()?,
                        selection: host.app.state().selection(),
                        point,
                        mouse,
                        issue: issue.clone(),
                        started: Instant::now(),
                    });
                    return None;
                }
            }
        }
        Some(Popup::new(point, host, hit.cloned(), mouse))
    })
    .flatten()
}

pub(super) unsafe fn finish(hwnd: HWND, timer: bool) -> Option<Popup> {
    with_host(hwnd, |host| {
        let pending = host.pending_menu.as_ref()?;
        let result = pending.answer.get().cloned();
        if result.is_none()
            && (!timer || pending.started.elapsed().as_millis() < u128::from(WAIT_MS))
        {
            return None;
        }
        KillTimer(hwnd, TIMER);
        let pending = host.pending_menu.take()?;
        if host.app.modal_open()
            || host.app.find_focused()
            || host.app.state().selection() != pending.selection
            || host.app.spelling_key().as_ref() != Some(&pending.key)
            || host.spelling.at(&host.app, pending.mouse) != Some(&pending.issue)
        {
            return None;
        }
        let issue = result.map(|choices| {
            let mut issue = pending.issue;
            issue.choices = choices;
            issue.dictionary = None;
            issue
        });
        Some(Popup::new(pending.point, host, issue, pending.mouse))
    })
    .flatten()
}

pub(super) unsafe fn resume(hwnd: HWND, timer: bool) {
    if let Some(menu) = finish(hwnd, timer) {
        if GetFocus() == hwnd {
            track(hwnd, menu);
        }
    }
}

unsafe fn track(
    hwnd: HWND,
    Popup {
        point,
        issue,
        choices,
        code,
    }: Popup,
) {
    let Some(menu) = build(
        issue.as_ref(),
        code.as_ref().map(|(_, label)| label.as_str()),
    ) else {
        return;
    };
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
    if id as usize == COPY_CODE {
        if let Some((target, _)) = code {
            dispatch(hwnd, Event::CopyCode(target));
        }
    } else {
        activate(hwnd, id, choices);
    }
}

pub(super) unsafe fn activate(hwnd: HWND, id: i32, choices: Picks) {
    if id > 0 && IsWindow(hwnd) != 0 {
        if let Some(index) = (id as usize).checked_sub(SUGGESTION) {
            if let Some(pick) = choices.into_iter().nth(index) {
                dispatch(hwnd, Event::CorrectSpelling(pick));
            }
        } else {
            SendMessageW(hwnd, WM_COMMAND, id as usize, 0);
        }
    }
}
