//! The focused editor owns one system caret. Windows handles blinking,
//! timeout and accessibility. During input, draw a steady mark in the
//! same pass as the text and keep the system position current. Native
//! Find and dialog controls manage their own carets.
use super::{present, with_host, Host, PaintPlan, HWND};
use crate::paint::{Color, OVERLAY_TEXT_MARGIN};
use kern_view::Rect;
use std::ptr;
use std::time::{Duration, Instant};
use windows_sys::Win32::{
    Graphics::Gdi::{CreateBitmap, DeleteObject, HBITMAP},
    System::Threading::GetCurrentThreadId,
    UI::{
        Input::KeyboardAndMouse::GetFocus,
        WindowsAndMessaging::{
            CreateCaret, DestroyCaret, GetGUIThreadInfo, HideCaret, KillTimer, SetCaretPos,
            SetTimer, ShowCaret, SystemParametersInfoW, GUITHREADINFO, SPI_GETCARETWIDTH,
        },
    },
};

pub(super) const TIMER: usize = 0x4341;
const STEADY: Duration = Duration::from_millis(120);

#[derive(Default)]
pub(super) struct State {
    width: Option<i32>,
    active: Option<Active>,
    fallback: bool,
    syncing: bool,
    deferred: bool,
    steady_until: Option<Instant>,
}

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
struct Shape {
    width: i32,
    height: i32,
    mask: u32,
}

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub(super) struct Placement {
    x: i32,
    y: i32,
    shape: Shape,
    pub(super) steady: bool,
}

fn pixel(color: Color) -> u32 {
    u32::from_le_bytes([color.b, color.g, color.r, 0])
}

fn placement(
    cell: Rect,
    clip: Rect,
    width: i32,
    background: Color,
    ink: Color,
) -> Option<Placement> {
    let edge = clip.right().round() as i32;
    let x = cell.x.round() as i32;
    let left = clip.x.round() as i32;
    let y = cell.y.max(clip.y).round() as i32;
    let bottom = cell.bottom().min(clip.bottom()).round() as i32;
    if x < left || x > edge || edge <= left || bottom <= y {
        return None;
    }
    let width = width.clamp(1, edge - left);
    // The bitmap is XORed over the destination. On the editor paper this
    // yields the exact caret color, and a second XOR restores the pixels.
    let mask = pixel(ink) ^ pixel(background);
    Some(Placement {
        steady: false,
        x: x.min(edge - width),
        y,
        shape: Shape {
            width,
            height: bottom - y,
            mask,
        },
    })
}

unsafe fn system_width() -> i32 {
    let mut value = 1u32;
    if SystemParametersInfoW(SPI_GETCARETWIDTH, 0, ptr::from_mut(&mut value).cast(), 0) != 0 {
        i32::try_from(value).unwrap_or(1).max(1)
    } else {
        1
    }
}

/// Reset the end of the input burst without posting a timer for each key.
/// A stale WM_TIMER must not turn the system blink on in mid-burst.
pub(super) unsafe fn typing(hwnd: HWND, host: &mut Host) {
    let state = &mut host.caret;
    if state.fallback || !host.app.is_focused() || host.app.modal_open() || host.app.find_focused()
    {
        return;
    }
    if state.steady_until.is_some() || SetTimer(hwnd, TIMER, STEADY.as_millis() as u32, None) != 0 {
        state.steady_until = Some(Instant::now() + STEADY);
    }
}

pub(super) unsafe fn timer(hwnd: HWND) {
    KillTimer(hwnd, TIMER);
    let Some(until) = with_host(hwnd, |h| h.caret.steady_until.take()).flatten() else {
        return;
    };
    if let Some(wait) = until.checked_duration_since(Instant::now()) {
        if SetTimer(hwnd, TIMER, (wait.as_millis() as u32).max(1), None) != 0 {
            with_host(hwnd, |h| h.caret.steady_until = Some(until));
            return;
        }
    }
    present::request(hwnd);
}

/// Prepare only geometry under the host borrow. Native caret calls can
/// notify external clients, so they run with the borrow gone.
pub(super) unsafe fn prepare(
    hwnd: HWND,
    host: &mut Host,
    plan: &mut PaintPlan,
) -> Option<Placement> {
    if !host.app.is_focused() || host.caret.fallback || GetFocus() != hwnd {
        return None;
    }
    let width = *host.caret.width.get_or_insert_with(|| system_width());
    let palette = plan.palette;
    let ink = palette.insertion_color();
    let document = plan.sheet.is_none() && plan.overlay.is_none() && !host.app.find_focused();
    let mut mark = None;
    for line in &mut plan.lines {
        let Some(cell) = line.caret.take() else {
            continue;
        };
        let visible = std::mem::take(&mut line.caret_visible);
        if document && visible && mark.is_none() {
            let (left, right) = line.clip.unwrap_or((0., plan.width));
            let clip = Rect::new(
                left.max(0.),
                0.,
                right.min(plan.width) - left.max(0.),
                plan.height,
            );
            mark = placement(cell, clip, width, palette.background, ink);
            if let Some(at) = mark.as_mut().filter(|_| host.caret.steady_until.is_some()) {
                at.steady = true;
                // Keeping this in the plan also dirties the line on handoff,
                // so a full or partial redraw will erase the steady mark.
                line.caret = Some(Rect::new(
                    at.x as f32,
                    at.y as f32,
                    at.shape.width as f32,
                    at.shape.height as f32,
                ));
                line.caret_visible = true;
            }
        }
    }
    if plan.sheet.is_some() || host.app.find_focused() {
        return None;
    }
    if let Some(picker) = &plan.overlay {
        let font = host.app.state().metrics().base().base().inner().gdi_font();
        let panel = picker.panel_rect();
        let left = panel.x + OVERLAY_TEXT_MARGIN;
        let right = panel.right() - OVERLAY_TEXT_MARGIN - font.ui_width(&picker.count);
        let x = left + font.ui_width(&format!("> {}", picker.query));
        let height = font.ui_height().min(picker.header_height);
        let clip = Rect::new(left, picker.query_y, right - left, height);
        return placement(
            Rect::new(x, picker.query_y, 1., height),
            clip,
            width,
            palette.find_bar,
            ink,
        );
    }
    mark
}

unsafe fn owns(hwnd: HWND) -> bool {
    let mut info = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    GetGUIThreadInfo(GetCurrentThreadId(), &mut info) != 0 && info.hwndCaret == hwnd
}

/// The application keeps the bitmap until Windows has released its caret.
struct Active {
    hwnd: HWND,
    at: Placement,
    bitmap: HBITMAP,
}

impl Active {
    /// Keep the same native shape alive through bursts of input. Every
    /// transition to a steady mark hides it exactly once and the reverse
    /// transition restores Windows blinking at the new location.
    unsafe fn update(&mut self, at: Placement) -> bool {
        if self.at.shape != at.shape || !owns(self.hwnd) {
            return false;
        }
        if !self.at.steady && at.steady && HideCaret(self.hwnd) == 0 {
            return false;
        }
        if (self.at.x != at.x || self.at.y != at.y) && SetCaretPos(at.x, at.y) == 0 {
            return false;
        }
        if self.at.steady && !at.steady && ShowCaret(self.hwnd) == 0 {
            return false;
        }
        self.at = at;
        true
    }

    unsafe fn new(hwnd: HWND, at: Placement) -> Option<Self> {
        let Shape {
            width,
            height,
            mask,
        } = at.shape;
        let mut bitmap = ptr::null_mut();
        if mask != 0 {
            // Unusually large accessibility settings or very tall objects
            // can use the native solid shape without allocating a mask.
            if let Some(count) = width.checked_mul(height).filter(|&p| p <= 65_536) {
                let pixels = vec![mask; count as usize];
                bitmap = CreateBitmap(width, height, 1, 32, pixels.as_ptr().cast());
            }
        }
        if CreateCaret(hwnd, bitmap, width, height) == 0 {
            if bitmap.is_null() {
                return None;
            }
            DeleteObject(bitmap);
            bitmap = ptr::null_mut();
            if CreateCaret(hwnd, bitmap, width, height) == 0 {
                return None;
            }
        }
        let active = Self { hwnd, at, bitmap };
        if GetFocus() != hwnd
            || SetCaretPos(at.x, at.y) == 0
            || (!at.steady && ShowCaret(hwnd) == 0)
        {
            return None;
        }
        Some(active)
    }
}

impl Drop for Active {
    fn drop(&mut self) {
        // SAFETY: an editor and its caret live on the same UI thread.
        // Another control may already have claimed the thread's caret.
        unsafe {
            if owns(self.hwnd) {
                DestroyCaret();
            }
            if !self.bitmap.is_null() {
                DeleteObject(self.bitmap);
            }
        }
    }
}

pub(super) unsafe fn release(hwnd: HWND) {
    if with_host(hwnd, |h| h.caret.steady_until.take())
        .flatten()
        .is_some()
    {
        KillTimer(hwnd, TIMER);
    }

    drop(with_host(hwnd, |h| h.caret.active.take()));
}

pub(super) unsafe fn settings_changed(hwnd: HWND) {
    with_host(hwnd, |h| {
        h.caret.width = None;
        h.caret.fallback = false;
    });
    if GetFocus() == hwnd {
        present::request(hwnd);
    }
}

/// User32 can notify clients synchronously. Keep the owner out of the
/// borrowed host and defer a nested update until the outer one completes.
/// Never replace a caret between BeginPaint and EndPaint, which maintain
/// their own hide count.
pub(super) unsafe fn sync(hwnd: HWND, mark: Option<Placement>) {
    let Some(mut active) = with_host(hwnd, |host| {
        let state = &mut host.caret;
        if state.syncing {
            state.deferred = true;
            return None;
        }
        if state.active.is_none() && mark.is_none() {
            return None;
        }
        state.syncing = true;
        Some(state.active.take())
    })
    .flatten() else {
        return;
    };

    if let Some(at) = mark.filter(|_| GetFocus() == hwnd) {
        if !active.as_mut().is_some_and(|a| a.update(at)) {
            drop(active.take());
            if GetFocus() == hwnd {
                active = Active::new(hwnd, at);
            }
        }
    }
    let focused = GetFocus() == hwnd;
    if mark.is_none() || !focused {
        drop(active.take());
    }
    let refresh = with_host(hwnd, |host| {
        let state = &mut host.caret;
        state.syncing = false;
        let deferred = std::mem::take(&mut state.deferred);
        state.active = active.take();
        if focused && mark.is_some() && state.active.is_none() {
            // Leave a painted mark on a desktop without native carets.
            // Retry on the next focus or system settings change.
            state.fallback = true;
            return true;
        }
        deferred
    });
    if refresh == Some(true) {
        present::request(hwnd);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_caret_clips_wide_and_partial_shapes_without_leaving_a_cell() {
        let clip = Rect::new(20., 12., 48., 31.);
        let paper = Color::rgb(255, 255, 255);
        let ink = Color::rgb(39, 191, 101);
        let place = |x, y, w| placement(Rect::new(x, y, 1., 19.), clip, w, paper, ink);
        let at = place(68., 9., 5).unwrap();
        assert_eq!(
            (at.x, at.y, at.shape.width, at.shape.height),
            (63, 12, 5, 16)
        );
        assert_eq!(at.shape.mask, 0x00d8409a);
        let at = place(21., 35., 95).unwrap();
        assert_eq!(
            (at.x, at.y, at.shape.width, at.shape.height),
            (20, 35, 48, 8)
        );
        assert!(place(19., 15., 1).is_none());
        assert!(place(69., 15., 1).is_none());
        assert!(place(21., 43., 1).is_none());
        assert!(place(21., -7., 1).is_none());
    }
}
