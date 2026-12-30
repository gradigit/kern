//! Windows wheel preferences. Cache the two system values for the lifetime
//! of a settings generation, shared by all editor tabs on the GUI thread.
use super::*;
use std::cell::Cell;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    SystemParametersInfoW, SPI_GETWHEELSCROLLCHARS, SPI_GETWHEELSCROLLLINES,
};

#[derive(Clone, Copy, Debug, PartialEq)]
struct Settings {
    lines: u32,
    chars: u32,
}

fn system_value(action: u32) -> u32 {
    let mut amount = 0u32;
    // SAFETY: both GET actions write one UINT. No setting is changed.
    if unsafe { SystemParametersInfoW(action, 0, std::ptr::from_mut(&mut amount).cast(), 0) } == 0 {
        3
    } else {
        amount
    }
}

thread_local! {static CURRENT:Cell<Option<Settings>>=const{Cell::new(None)};}

fn current() -> Settings {
    CURRENT.with(|cached| {
        if let Some(settings) = cached.get() {
            return settings;
        }
        let settings = Settings {
            lines: system_value(SPI_GETWHEELSCROLLLINES),
            chars: system_value(SPI_GETWHEELSCROLLCHARS),
        };
        cached.set(Some(settings));
        settings
    })
}

pub(super) fn settings_changed() {
    CURRENT.set(None);
}

/// Positive wheel motion goes up for WM_MOUSEWHEEL and right for
/// WM_MOUSEHWHEEL. Preserve fractional detents from precision wheels.
pub(super) unsafe fn handle(hwnd: HWND, message: u32, wp: WPARAM, lp: LPARAM) {
    const SHIFT: usize = 4;
    const CTRL: usize = 8;
    let delta = (wp >> 16) as i16;
    if delta == 0 {
        return;
    }
    let horizontal = message == WM_MOUSEHWHEEL;
    if !horizontal && wp & CTRL != 0 && !modal_open(hwnd) {
        typography::wheel(hwnd, delta);
        return;
    }
    let settings = current();
    let detents = f32::from(delta) / WHEEL_DELTA as f32;
    let mut location = None;
    if horizontal || wp & (SHIFT | CTRL) == SHIFT {
        let (x, y) = mouse_position(lp);
        let mut point = POINT {
            x: x as i32,
            y: y as i32,
        };
        if ScreenToClient(hwnd, &mut point) != 0 {
            location = Some((point.x as f32, point.y as f32));
        }
    }
    let event = with_host(hwnd, |host| {
        host.wheel_remainder = 0;
        if let Some((x, y)) = location {
            if let Some(width) = host.app.table_wheel_distance(x, y, settings.chars) {
                let delta = if horizontal { detents } else { -detents } * width;
                return (delta != 0.).then_some(Event::PanTable { x, y, delta });
            }
        }
        if horizontal || settings.lines == 0 {
            return None;
        }
        Some(Event::Wheel(
            -detents * host.app.wheel_distance(settings.lines),
        ))
    });
    if let Some(Some(event)) = event {
        // Keep ranges, caret, native scrollbar and hover feedback in sync.
        dispatch(hwnd, event);
    }
}

#[cfg(test)]
pub(super) fn set_for_test(lines: u32, chars: u32) {
    CURRENT.set(Some(Settings { lines, chars }));
}
