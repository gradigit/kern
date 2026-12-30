//! UI Automation can enter through a COM worker. Only the window thread
//! may touch the editor. Keep requests with their originating provider and
//! send a number through the window queue. No pointer crosses that boundary.
use super::{
    buttons::Target,
    lock,
    picker::{self, Key, Part},
    A11yHost, AccessibleText, App, Shared, TextMetrics,
};
use crate::{AccessibleAction, Event};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use windows::core::{Error, Result, HRESULT};
use windows::Win32::UI::Accessibility::{UIA_E_ELEMENTNOTAVAILABLE, UIA_E_INVALIDOPERATION};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    PostMessageW, SendMessageTimeoutW, SMTO_ABORTIFHUNG, SMTO_ERRORONEXIT, WM_APP,
};

pub(crate) const REQUEST: u32 = WM_APP + 42;
static NEXT: AtomicUsize = AtomicUsize::new(1);

enum Command {
    Document(AccessibleAction, bool),
    Focus,
    Picker(Key, picker::Action),
    Button(Target),
}

pub(super) struct Request {
    id: usize,
    text: Arc<AccessibleText>,
    command: Command,
}

pub(crate) struct Dispatch {
    pub event: Event,
    pub menu: bool,
}

impl A11yHost {
    pub(crate) fn for_window(window: usize) -> Self {
        Self {
            window,
            ..Self::default()
        }
    }

    pub(crate) fn requests_focus(&self, id: usize) -> bool {
        self.bridge.as_ref().is_some_and(|b| {
            let state = lock(&b.shared);
            state.pending.iter().any(|r| {
                r.id == id
                    && Arc::ptr_eq(&r.text, &state.text)
                    && match r.command {
                        Command::Focus => state.picker.is_none(),
                        Command::Picker(key, picker::Action::Focus) => {
                            state.picker.as_ref().and_then(|v| v.resolve(key)).is_some()
                        }
                        _ => false,
                    }
            })
        })
    }

    pub(crate) fn take<M: TextMetrics + Clone>(
        &self,
        id: usize,
        app: &App<M>,
        enabled: bool,
    ) -> Option<Dispatch> {
        let mut state = lock(&self.bridge.as_ref()?.shared);
        let i = state.pending.iter().position(|r| r.id == id)?;
        let r = state.pending.swap_remove(i);
        // A synchronous focus change can also enter this window. Recheck
        // revision, list, and original item identity after any such call.
        if !enabled || !Arc::ptr_eq(&r.text, &state.text) {
            return None;
        }
        let event = match r.command {
            Command::Document(action, menu) if !app.modal_open() => {
                return Some(Dispatch {
                    event: Event::Accessible(action),
                    menu,
                })
            }
            Command::Focus if !app.modal_open() => Event::Focus(true),
            Command::Button(target) if !app.modal_open() && state.button(target).is_some() => {
                match target {
                    Target::Copy(t) => Event::CopyCode(t),
                    Target::Task { offset, .. } if app.state().composition().is_none() => {
                        Event::Accessible(AccessibleAction::ToggleTask(offset))
                    }
                    _ => return None,
                }
            }
            Command::Picker(key, action) if app.picker_open() && !app.settings_open() => {
                let view = state.picker.as_ref()?;
                let part = view.resolve(key)?;
                let event = match (part, action) {
                    (Part::Query, picker::Action::Filter(text)) => Event::OverlayQueryChanged(text),
                    (
                        Part::Item { hint, .. },
                        a @ (picker::Action::Select
                        | picker::Action::Invoke
                        | picker::Action::Focus),
                    ) => Event::OverlaySelect {
                        position: hint,
                        activate: matches!(a, picker::Action::Invoke),
                    },
                    (_, picker::Action::Focus) => Event::Focus(true),
                    _ => return None,
                };
                state.picker_focus = Some((key.epoch, part));
                event
            }
            _ => return None,
        };
        Some(Dispatch { event, menu: false })
    }
}

impl Drop for super::A11yBridge {
    fn drop(&mut self) {
        let mut state = lock(&self.shared);
        // A client might keep a range alive after closing its tab.
        // Drop the rope, visible layout and queued edits with the window.
        *state = super::Published::default();
    }
}

pub(super) fn submit(
    shared: &Shared,
    menu: bool,
    make: impl FnOnce(&AccessibleText) -> AccessibleAction,
) -> Result<()> {
    send(shared, |text| Command::Document(make(text), menu))
}

pub(super) fn button(shared: &Shared, target: Target) -> Result<()> {
    send(shared, |_| Command::Button(target))
}

pub(super) fn focus(shared: &Shared) -> Result<()> {
    send(shared, |_| Command::Focus)
}

pub(super) fn picker(shared: &Shared, key: Key, action: picker::Action) -> Result<()> {
    send(shared, |_| Command::Picker(key, action))
}

fn send(shared: &Shared, make: impl FnOnce(&AccessibleText) -> Command) -> Result<()> {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let (hwnd, post) = {
        let mut state = lock(shared);
        if state.window == 0 {
            return Err(picker::unavailable());
        }
        let text = Arc::clone(&state.text);
        let command = make(&text);
        if let Command::Picker(key, _) = &command {
            state
                .picker
                .as_ref()
                .and_then(|v| v.resolve(*key))
                .ok_or_else(picker::unavailable)?;
        }
        if let Command::Button(target) = command {
            state.button(target).ok_or_else(picker::unavailable)?;
        }
        let post = matches!(
            command,
            Command::Picker(_, picker::Action::Invoke) | Command::Button(Target::Copy(_))
        );
        state.pending.push(Request { id, text, command });
        (state.window, post)
    };
    // Invoke can open a modal dialog. A screen reader must regain control
    // before the dialog can require any input. Other calls return after the
    // changed selection or filter is readable. No lock crosses either call.
    // SAFETY: a numeric request id and a stack out parameter valid for
    // the call. Only the issuing bridge can retrieve the payload.
    let ok = unsafe {
        if post {
            PostMessageW(hwnd as _, REQUEST, id, 0) != 0
        } else {
            let mut applied = 0;
            SendMessageTimeoutW(
                hwnd as _,
                REQUEST,
                id,
                0,
                SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT,
                15000,
                &mut applied,
            ) != 0
                && applied == 1
        }
    };
    if ok {
        return Ok(());
    }
    let mut state = lock(shared);
    state.pending.retain(|r| r.id != id);
    let error = if state.window == 0 {
        UIA_E_ELEMENTNOTAVAILABLE
    } else {
        UIA_E_INVALIDOPERATION
    };
    Err(Error::from_hresult(HRESULT(error as i32)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kern_view::MockMetrics;

    #[test]
    fn posted_row_actions_follow_identity_and_expire_with_their_list() {
        let mut app = App::from_text(MockMetrics::monospace(), "# Alpha\n\n# Beta\n", 480., 260.);
        app.handle(Event::OutlineRequested);
        let mut host = A11yHost::default();
        let _root = host.root_provider(&app).unwrap();
        let shared = host.bridge.as_ref().unwrap().shared.clone();
        let post = |id, position| {
            let mut s = lock(&shared);
            let v = s.picker.as_ref().unwrap();
            let key = v.key(v.row(position).unwrap());
            let text = s.text.clone();
            s.pending.push(Request {
                id,
                text,
                command: Command::Picker(key, picker::Action::Invoke),
            });
        };
        post(10, 0);
        post(11, 1);
        post(12, 1);
        app.handle(Event::OverlayQueryChanged("beta".into()));
        host.publish(&app).unwrap();
        // The new first row is Beta, never apply Alpha's pending Invoke.
        assert!(host.take(10, &app, true).is_none());
        let action = host.take(11, &app, true).unwrap();
        assert!(matches!(
            action.event,
            Event::OverlaySelect {
                position: 0,
                activate: true
            }
        ));
        app.handle(action.event);
        assert_eq!(
            app.state().selection().head.offset,
            app.text().find("Beta").unwrap()
        );
        host.publish(&app).unwrap();
        app.handle(Event::OutlineRequested);
        host.publish(&app).unwrap();
        assert!(
            host.take(12, &app, true).is_none(),
            "opening another list invalidates queued actions"
        );
        post(13, 1);
        assert!(
            host.take(13, &app, false).is_none(),
            "the editor is disabled behind a dialog"
        );
        assert!(lock(&shared).pending.is_empty());
    }
}
