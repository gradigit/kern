//! Coalesce editor requests without marking the entire client dirty.
//! Extend any Windows expose region with the changed document band and
//! lower controls before BeginPaint computes the destination clip.
use super::{caret, code, Host, PaintPlan, Redraw, HWND, RECT};
use std::ptr;
use windows_sys::Win32::Graphics::Gdi::{
    InvalidateRect, RedrawWindow, RDW_INTERNALPAINT, RDW_NOCHILDREN,
};

pub(super) unsafe fn request(hwnd: HWND) {
    if RedrawWindow(
        hwnd,
        ptr::null(),
        ptr::null_mut(),
        RDW_INTERNALPAINT | RDW_NOCHILDREN,
    ) == 0
    {
        InvalidateRect(hwnd, ptr::null(), 0);
    }
}

pub(super) struct Frame {
    pub plan: PaintPlan,
    pub redraw: Redraw,
    pub client: RECT,
    pub caret: Option<caret::Placement>,
}

impl Frame {
    pub(super) unsafe fn prepare(hwnd: HWND, host: &mut Host) -> Self {
        code::refresh(hwnd, host);
        host.spelling.refresh(hwnd, &host.app);
        let mut plan = host.app.paint_plan_with_spelling(host.spelling.issues());
        if let Some(picker) = &mut plan.overlay {
            let font = host.app.state().metrics().base().base().inner().gdi_font();
            (picker.query, picker.preedit) = host.app.native_picker_header(&font, &picker.count);
        }
        let caret = caret::prepare(hwnd, host, &mut plan);
        let redraw = host
            .buffer
            .frame
            .as_ref()
            .map_or(Redraw::Full, |(_, old)| plan.redraw_from(old));
        let mut client = RECT::default();
        super::GetClientRect(hwnd, &mut client);
        Self {
            plan,
            redraw,
            client,
            caret,
        }
    }

    pub(super) unsafe fn invalidate(&self, hwnd: HWND) {
        match self.redraw {
            Redraw::Full => {
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            Redraw::Reuse => {}
            Redraw::Band(top, bottom) => {
                let update = |top: i32, bottom: i32| {
                    let r = RECT {
                        left: 0,
                        top,
                        right: self.client.right,
                        bottom,
                    };
                    if bottom > top && InvalidateRect(hwnd, &r, 0) == 0 {
                        InvalidateRect(hwnd, ptr::null(), 0);
                    }
                };
                update(top, bottom);
                if let Some(y) = self
                    .plan
                    .find
                    .as_ref()
                    .map(|f| f.y)
                    .or_else(|| self.plan.status.as_ref().map(|s| s.rect.y))
                {
                    update(y.round() as i32, self.client.bottom);
                }
            }
        }
    }
}

/// A large document can move by several pages before a single pixel
/// changes on the native scroll bar. Let Windows compute the actual thumb
/// and arrow states so zoom, tracking and different themes use its rounding.
#[derive(Debug, PartialEq, Eq)]
struct ScrollBar {
    bounds: [i32; 4],
    buttons: i32,
    thumb: (i32, i32),
    states: [u32; 6],
}

unsafe fn scroll_bar(hwnd: HWND) -> Option<ScrollBar> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetScrollBarInfo, OBJID_VSCROLL, SCROLLBARINFO,
    };
    let mut bar = SCROLLBARINFO {
        cbSize: std::mem::size_of::<SCROLLBARINFO>() as u32,
        ..Default::default()
    };
    if GetScrollBarInfo(hwnd, OBJID_VSCROLL, &mut bar) == 0 {
        return None;
    }
    let r = bar.rcScrollBar;
    Some(ScrollBar {
        bounds: [r.left, r.top, r.right, r.bottom],
        buttons: bar.dxyLineButton,
        thumb: (bar.xyThumbTop, bar.xyThumbBottom),
        states: bar.rgstate,
    })
}

/// Keep the full 32-bit position current, including subpixel thumb moves.
/// Only queue non-client painting if the native appearance changed.
pub(super) unsafe fn scroll(hwnd: HWND, info: &super::SCROLLINFO) {
    use super::{SetScrollInfo, SB_VERT};
    use windows_sys::Win32::Graphics::Gdi::{RDW_FRAME, RDW_INVALIDATE};
    let Some(old) = scroll_bar(hwnd) else {
        SetScrollInfo(hwnd, SB_VERT, info, 1);
        return;
    };
    SetScrollInfo(hwnd, SB_VERT, info, 0);
    if scroll_bar(hwnd).as_ref() != Some(&old)
        && RedrawWindow(
            hwnd,
            ptr::null(),
            ptr::null_mut(),
            RDW_INVALIDATE | RDW_FRAME | RDW_NOCHILDREN,
        ) == 0
    {
        SetScrollInfo(hwnd, SB_VERT, info, 1);
    }
}
