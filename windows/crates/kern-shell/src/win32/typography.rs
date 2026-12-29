//! Font and zoom actions for the document. A wheel gesture can produce
//! several fractional deltas. Reflow only on a whole step, persist once
//! after the last step, and flush before closing the window.
use super::*;
use windows_sys::Win32::Graphics::Gdi::{DEFAULT_CHARSET, FW_NORMAL, LOGFONTW};
use windows_sys::Win32::UI::Controls::Dialogs::{
    ChooseFontW, CF_FORCEFONTEXIST, CF_INITTOLOGFONTSTRUCT, CF_LIMITSIZE, CF_NOSTYLESEL,
    CF_NOVERTFONTS, CF_SCREENFONTS, CHOOSEFONTW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::KillTimer;

pub(super) const ZOOM_TIMER: usize = 0x5a4d;

fn accumulate(remainder: &mut i32, delta: i16) -> i32 {
    let steps = *remainder + i32::from(delta);
    *remainder = steps % WHEEL_DELTA as i32;
    steps / WHEEL_DELTA as i32
}

pub(super) unsafe fn wheel(hwnd: HWND, delta: i16) {
    let update = with_host(hwnd, |host| {
        let steps = accumulate(&mut host.wheel_remainder, delta);
        if steps == 0 {
            return None;
        }
        let mut config = host.app.config().clone();
        crate::settings_sheet::adjust(
            &mut config,
            crate::settings_sheet::SettingsRow::FontSize,
            steps,
        )
        .then_some(config)
    });
    if let Some(Some(config)) = update {
        dispatch_inner(hwnd, Event::SettingsChanged(config), true);
    }
}

pub(super) unsafe fn coalesce_zoom(hwnd: HWND, effects: &mut Vec<Effect>) {
    let Some(at) = effects
        .iter()
        .position(|effect| matches!(effect, Effect::SaveConfig(_)))
    else {
        return;
    };
    if SetTimer(hwnd, ZOOM_TIMER, 400, None) == 0 {
        return;
    }
    if let Effect::SaveConfig(config) = effects.remove(at) {
        with_host(hwnd, |host| host.pending_zoom = Some(config));
    }
}

pub(super) unsafe fn drop_pending(hwnd: HWND) -> Option<Config> {
    let pending = with_host(hwnd, |host| host.pending_zoom.take()).flatten();
    if pending.is_some() {
        KillTimer(hwnd, ZOOM_TIMER);
    }
    pending
}

pub(super) unsafe fn flush_zoom(hwnd: HWND) {
    if let Some(config) = drop_pending(hwnd) {
        apply_effects(hwnd, vec![Effect::SaveConfig(config)]);
    }
}

pub(super) unsafe fn choose(hwnd: HWND) {
    choose_for(hwnd, frame::owner(hwnd));
}

pub(super) unsafe fn choose_for(hwnd: HWND, owner: HWND) {
    // ChooseFontW runs a modal message loop. Copy out its inputs and
    // re-read the latest config after the dialog releases its owner.
    let Some((mut font, size)) = with_host(hwnd, |host| {
        let config = host.app.config();
        let mut font = LOGFONTW {
            lfHeight: -crate::paint::scale_for_dpi(config.font_size.round() as i32, host.app.dpi()),
            lfWeight: FW_NORMAL as i32,
            lfCharSet: DEFAULT_CHARSET,
            ..Default::default()
        };
        let face = host
            .app
            .state()
            .metrics()
            .base()
            .base()
            .inner()
            .dwrite()
            .map(|m| m.family(kern_layout::ShapeStyle::REGULAR))
            .unwrap_or(crate::config::DEFAULT_FONT_FAMILY);
        for (dest, unit) in font.lfFaceName[..31].iter_mut().zip(face.encode_utf16()) {
            *dest = unit;
        }
        (font, config.font_size)
    }) else {
        return;
    };
    let mut dialog = CHOOSEFONTW {
        lStructSize: std::mem::size_of::<CHOOSEFONTW>() as u32,
        hwndOwner: owner,
        lpLogFont: &mut font,
        iPointSize: (size * 7.5).round() as i32,
        nSizeMin: (crate::config::MIN_FONT_SIZE * 0.75).ceil() as i32,
        nSizeMax: (crate::config::MAX_FONT_SIZE * 0.75).floor() as i32,
        Flags: CF_SCREENFONTS
            | CF_FORCEFONTEXIST
            | CF_INITTOLOGFONTSTRUCT
            | CF_LIMITSIZE
            | CF_NOSTYLESEL
            | CF_NOVERTFONTS,
        ..Default::default()
    };
    if ChooseFontW(&mut dialog) == 0 {
        let code = CommDlgExtendedError();
        if code != 0 {
            warning_box(
                hwnd,
                &format!("Windows could not open the font dialog (error {code})."),
            );
        }
        return;
    }
    let Some(mut config) = with_host(hwnd, |host| host.app.config().clone()) else {
        return;
    };
    let len = font
        .lfFaceName
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(font.lfFaceName.len());
    config.font_family = String::from_utf16_lossy(&font.lfFaceName[..len]);
    // CHOOSEFONT uses tenths of a point, config uses pixels at 96 DPI.
    config.font_size = (dialog.iPointSize as f32 / 7.5).round();
    dispatch(hwnd, Event::SettingsChanged(config));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn precision_wheel_handles_partial_steps_reversals_and_multiple_notches() {
        let mut remainder = 0;
        let result = [40, 40, -20, 60, 260, -20, -245, 125].map(|d| accumulate(&mut remainder, d));
        assert_eq!(result, [0, 0, 0, 1, 2, 0, -2, 1]);
        assert_eq!(remainder, 0);
    }
}
