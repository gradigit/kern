//! Outbound COM calls run at the top of the Windows message loop.
//! SendMessage callers can then return before UIA dispatches notifications
//! or disconnects a provider. UIA can re-enter the app during either call.
use super::{A11yHost, A11yNotification, IRawElementProviderSimple};
use std::cell::{Cell, RefCell};
use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    UI::Accessibility::{
        UiaDisconnectAllProviders, UiaDisconnectProvider, UiaReturnRawElementProvider,
    },
};
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_NULL};

enum Delivery {
    Changed(A11yNotification),
    Closed(IRawElementProviderSimple),
}

thread_local! {
    static PENDING:RefCell<Vec<Delivery>>=const{RefCell::new(Vec::new())};
    static ACTIVE:Cell<bool>=const{Cell::new(false)};
}

fn queue(item: Delivery) {
    let wake = PENDING.with(|p| {
        let mut p = p.borrow_mut();
        p.push(item);
        p.len() == 1
    });
    if wake {
        // SAFETY: a null destination posts WM_NULL to the calling thread.
        // This wakes GetMessage even for the last tab of a tray session.
        unsafe {
            PostMessageW(std::ptr::null_mut(), WM_NULL, 0, 0);
        }
    }
}

impl A11yNotification {
    pub(crate) fn defer(self) {
        queue(Delivery::Changed(self));
    }
}

impl A11yHost {
    pub(crate) fn detach(&mut self) {
        if let Some(bridge) = self.bridge.take() {
            queue(Delivery::Closed(bridge.element.clone()));
        }
    }
}

/// Notify UIA when either the document or its containing frame is destroyed.
/// The caller has already stopped answering WM_GETOBJECT on this handle.
pub(crate) unsafe fn destroyed(hwnd: *mut std::ffi::c_void) {
    if ACTIVE.get() {
        // SAFETY: the caller is handling WM_DESTROY for this window.
        unsafe {
            UiaReturnRawElementProvider(HWND(hwnd), WPARAM(0), LPARAM(0), None);
        }
    }
}

pub(super) fn used() {
    ACTIVE.set(true);
}

pub(crate) fn deliver() {
    if PENDING.with(|p| p.borrow().is_empty()) {
        return;
    }
    let mut items = PENDING.take();
    for item in items.drain(..) {
        match item {
            Delivery::Changed(event) => event.raise(),
            Delivery::Closed(element) => {
                // SAFETY: retained COM reference. No synchronous window
                // message or editor borrow is active on this thread.
                unsafe {
                    let _ = UiaDisconnectProvider(&element);
                }
            }
        }
    }
    PENDING.with(|q| {
        let mut q = q.borrow_mut();
        if q.is_empty() {
            *q = items;
        }
    });
}

pub(crate) fn shutdown() {
    deliver();
    if ACTIVE.replace(false) {
        // SAFETY: all top-level and editor windows have been destroyed.
        unsafe {
            let _ = UiaDisconnectAllProviders();
        }
    }
}
