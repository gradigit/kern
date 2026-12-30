//! Continue a selection while the pointer is held beyond the editor.
//! The window owns the timer. There is no work between gestures.
use super::*;
use windows_sys::Win32::UI::WindowsAndMessaging::KillTimer;

pub(super) const TIMER: usize = 0x4452;
const INTERVAL_MS: u32 = 30;

unsafe fn send_drag(hwnd: HWND, x: f32, y: f32) {
    dispatch(
        hwnd,
        Event::Mouse(MouseEvent {
            kind: MouseKind::Drag,
            x,
            y,
            modifiers: modifiers(),
        }),
    );
}

pub(super) unsafe fn stop(hwnd: HWND) {
    if with_host(hwnd, |host| host.drag_scroll.take().is_some()).unwrap_or(false) {
        KillTimer(hwnd, TIMER);
    }
}

pub(super) unsafe fn moved(hwnd: HWND, x: f32, y: f32) {
    // Coalesce high-frequency movement outside the viewport. Repeated
    // SetTimer calls would postpone the next tick until movement stopped.
    if with_host(hwnd, |host| {
        if host.drag_scroll.is_some() && host.app.can_scroll_selection(y) {
            host.drag_scroll = Some((x, y));
            return true;
        }
        false
    })
    .unwrap_or(false)
    {
        return;
    }
    stop(hwnd);
    send_drag(hwnd, x, y);
    if GetCapture() == hwnd
        && with_host(hwnd, |host| host.app.can_scroll_selection(y)).unwrap_or(false)
        && SetTimer(hwnd, TIMER, INTERVAL_MS, None) != 0
    {
        with_host(hwnd, |host| host.drag_scroll = Some((x, y)));
    }
}

pub(super) unsafe fn tick(hwnd: HWND) {
    // KillTimer can leave a posted message. Recheck capture, the active
    // selection and the latest point before acting on it.
    let pending = with_host(hwnd, |host| {
        let (x, y) = host.drag_scroll?;
        host.app
            .can_scroll_selection(y)
            .then_some((x, y, host.app.state().scroll()))
    })
    .flatten();
    let Some((x, y, before)) = pending.filter(|_| GetCapture() == hwnd) else {
        return stop(hwnd);
    };
    send_drag(hwnd, x, y);
    if !with_host(hwnd, |host| {
        host.app.state().scroll() != before && host.app.can_scroll_selection(y)
    })
    .unwrap_or(false)
    {
        stop(hwnd);
    }
}
