//! UI Automation can enter through a COM worker. Only the window thread
//! may touch the editor. Keep requests with their originating provider and
//! send a number through the window queue. No pointer crosses that boundary.
use super::{lock, A11yHost, AccessibleText, Shared};
use crate::AccessibleAction;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use windows::core::{Error, Result, HRESULT};
use windows::Win32::UI::Accessibility::{UIA_E_ELEMENTNOTAVAILABLE, UIA_E_INVALIDOPERATION};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    SendMessageTimeoutW, SMTO_ABORTIFHUNG, SMTO_ERRORONEXIT, WM_APP,
};

pub(crate) const REQUEST: u32 = WM_APP + 42;
static NEXT: AtomicUsize = AtomicUsize::new(1);

pub(super) struct Request {
    id: usize,
    text: Arc<AccessibleText>,
    action: AccessibleAction,
    menu: bool,
}

impl A11yHost {
    pub(crate) fn for_window(window: usize) -> Self {
        Self {
            window,
            ..Self::default()
        }
    }

    pub(crate) fn take(&self, id: usize) -> Option<(AccessibleAction, bool)> {
        let mut state = lock(&self.bridge.as_ref()?.shared);
        let i = state.pending.iter().position(|r| r.id == id)?;
        let r = state.pending.swap_remove(i);
        // Selection offsets must still describe the revision that issued
        // the request, even if a different file has since opened in this tab.
        Arc::ptr_eq(&r.text, &state.text).then_some((r.action, r.menu))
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
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let hwnd = {
        let mut state = lock(shared);
        if state.window == 0 {
            return Err(Error::from_hresult(HRESULT(
                UIA_E_ELEMENTNOTAVAILABLE as i32,
            )));
        }
        let text = Arc::clone(&state.text);
        let action = make(&text);
        state.pending.push(Request {
            id,
            text,
            action,
            menu,
        });
        state.window
    };
    // UIA notifications raised by dispatch can re-enter this provider.
    // Do not hold the published snapshot lock during the window call.
    let mut applied = 0;
    // SAFETY: a numeric request id and a stack out parameter valid for
    // the call. Only the issuing bridge can retrieve the payload.
    let sent = unsafe {
        SendMessageTimeoutW(
            hwnd as _,
            REQUEST,
            id,
            0,
            SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT,
            15000,
            &mut applied,
        )
    };
    if sent != 0 && applied == 1 {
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
