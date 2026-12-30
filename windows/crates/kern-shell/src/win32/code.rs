//! Pointer tracking and short-lived clipboard feedback for code blocks.
//! A timer is armed only for a pending leave or successful copy.
pub(super) mod tips;
use super::{with_host, Host};
use crate::CodeTarget;
use std::{
    ptr,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::HWND,
    Graphics::Gdi::InvalidateRect,
    UI::{
        Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT},
        WindowsAndMessaging::{KillTimer, SetTimer},
    },
};

pub(super) const LEAVE: usize = 0x434c;
pub(super) const FEEDBACK: usize = 0x4346;
const GRACE: Duration = Duration::from_millis(120);

#[derive(Default)]
pub(super) struct Hover {
    point: Option<(f32, f32)>,
    active: Option<CodeTarget>,
    hide_at: Option<Instant>,
}

unsafe fn arm(hwnd: HWND, id: usize, wait: Duration) -> bool {
    SetTimer(hwnd, id, (wait.as_millis() as u32).max(1), None) != 0
}

/// Re-evaluate a stationary pointer after edits, scrolling or layout changes.
pub(super) unsafe fn refresh(hwnd: HWND, host: &mut Host) -> bool {
    let hover = &mut host.code;
    let Some((x, y)) = hover.point else {
        return false;
    };
    let target = host.app.code_at_point(x, y);
    if target.is_none() && hover.active.is_some() {
        return schedule_leave(hwnd, host);
    }
    if hover.hide_at.take().is_some() {
        KillTimer(hwnd, LEAVE);
    }
    hover.active = target;
    apply_hover(host, target)
}

fn apply_hover(host: &mut Host, target: Option<CodeTarget>) -> bool {
    let changed = host.app.set_code_hover(target);
    #[cfg(feature = "uia")]
    if changed {
        host.a11y.publish_code(&host.app, None);
    }
    changed
}

unsafe fn schedule_leave(hwnd: HWND, host: &mut Host) -> bool {
    if host.code.active.is_none() || host.code.hide_at.is_some() {
        return false;
    }
    if arm(hwnd, LEAVE, GRACE) {
        host.code.hide_at = Some(Instant::now() + GRACE);
        return false;
    }
    host.code.active = None;
    apply_hover(host, None)
}

pub(super) unsafe fn pointer(hwnd: HWND, point: Option<(f32, f32)>) {
    if with_host(hwnd, |host| {
        if point.is_some() && host.code.point.is_none() {
            let mut info = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            if TrackMouseEvent(&mut info) == 0 {
                return false;
            }
        }
        host.code.point = point;
        if point.is_none() {
            schedule_leave(hwnd, host)
        } else {
            refresh(hwnd, host)
        }
    }) == Some(true)
    {
        InvalidateRect(hwnd, ptr::null(), 0);
    }
}

pub(super) unsafe fn copy(hwnd: HWND, target: CodeTarget, text: &str) -> bool {
    if !super::set_clipboard(hwnd, text) {
        return false;
    }
    if with_host(hwnd, |host| {
        let active = host.app.code_copied(target, Instant::now());
        #[cfg(feature = "uia")]
        if active {
            host.a11y.publish_code(&host.app, Some(target));
        }
        active
    }) == Some(true)
    {
        tick(hwnd, FEEDBACK);
    }
    true
}

pub(super) unsafe fn tick(hwnd: HWND, id: usize) {
    KillTimer(hwnd, id);
    if with_host(hwnd, |host| {
        let now = Instant::now();
        if id == LEAVE {
            let Some(until) = host.code.hide_at else {
                return false;
            };
            if until > now && arm(hwnd, id, until - now) {
                return false;
            }
            host.code.hide_at = None;
            host.code.active = None;
            return apply_hover(host, None);
        }
        if let Some(wait) = host.app.expire_code_feedback(now) {
            if !arm(hwnd, id, wait) {
                host.app.expire_code_feedback(now + Duration::from_secs(1));
            }
        }
        #[cfg(feature = "uia")]
        host.a11y.publish_code(&host.app, None);
        true
    }) == Some(true)
    {
        InvalidateRect(hwnd, ptr::null(), 0);
    }
}
