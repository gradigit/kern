//! Native Windows color preferences, theme menu and local theme import.
use super::*;
use crate::{Color, CustomTheme, ThemeChoice};
use std::cell::Cell;
use std::io::Read;
use windows::UI::ViewManagement::{UIColorType, UISettings};
use windows_sys::Win32::{
    Graphics::{
        Dwm::{
            DwmSetWindowAttribute, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
        },
        Gdi::{GetSysColor, COLOR_HIGHLIGHT, COLOR_HOTLIGHT, COLOR_WINDOW, COLOR_WINDOWTEXT},
    },
    UI::{
        Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
        WindowsAndMessaging::{
            CheckMenuRadioItem, GetMenuState, SystemParametersInfoW, HMENU, MF_BYCOMMAND,
            SPI_GETHIGHCONTRAST,
        },
    },
};

const FIRST: usize = 800;
const IMPORT: usize = FIRST + ThemeChoice::ALL.len();

thread_local! {
    // Opening tabs doesn't need to activate a WinRT object. The frame
    // refreshes this on system color, theme and settings broadcasts.
    static CURRENT: Cell<Option<Palette>> = const { Cell::new(None) };
}

unsafe fn read_colors() -> Palette {
    let mut hc = HIGHCONTRASTW {
        cbSize: std::mem::size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    if SystemParametersInfoW(SPI_GETHIGHCONTRAST, hc.cbSize, (&raw mut hc).cast(), 0) != 0
        && hc.dwFlags & HCF_HIGHCONTRASTON != 0
    {
        let system = |index| {
            let [r, g, b, _] = GetSysColor(index).to_le_bytes();
            Color::rgb(r, g, b)
        };
        let background = system(COLOR_WINDOW);
        let text = system(COLOR_WINDOWTEXT);
        let link = system(COLOR_HOTLIGHT);
        let highlight = system(COLOR_HIGHLIGHT);
        // Text runs retain their foregrounds over selection and find fills.
        return Palette {
            background,
            text,
            marker: text,
            link,
            code: text,
            widget: link,
            math: text,
            caret: text,
            composition: text,
            find_bar: background,
            selection: background.mix(highlight, 92),
            find_hit: background.mix(text, 44),
            find_active: background.mix(highlight, 126),
            diagram_node_fill: background,
            diagram_node_border: link,
            diagram_node_text: text,
            diagram_edge: text,
            diagram_edge_text: text,
            document: None,
        };
    }
    // Windows defines apps in dark mode by the brightness of the foreground.
    let dark = UISettings::new()
        .and_then(|s| s.GetColorValue(UIColorType::Foreground))
        .is_ok_and(|c| 5 * u32::from(c.R) + 2 * u32::from(c.G) + u32::from(c.B) > 8 * 128);
    if dark {
        Palette::DARK
    } else {
        Palette::LIGHT
    }
}

pub(super) unsafe fn system(refresh: bool) -> Palette {
    if !refresh {
        if let Some(value) = CURRENT.get() {
            return value;
        }
    }
    let palette = read_colors();
    CURRENT.set(Some(palette));
    palette
}

/// Older Windows builds can decline the dark non-client frame request.
pub(super) unsafe fn caption(window: HWND, palette: Palette) {
    let dark = u32::from(palette.background.relative_luminance() < 0.3);
    // Set both caption colors on Windows 11 so an inactive frame can
    // change appearances without waiting for an activation transition.
    for (attribute, value) in [
        (DWMWA_USE_IMMERSIVE_DARK_MODE, dark),
        (DWMWA_CAPTION_COLOR, crate::gdi::colorref(palette.find_bar)),
        (DWMWA_TEXT_COLOR, crate::gdi::colorref(palette.text)),
    ] {
        DwmSetWindowAttribute(
            window,
            attribute as u32,
            (&raw const value).cast(),
            std::mem::size_of_val(&value) as u32,
        );
    }
    InvalidateRect(window, ptr::null(), 1);
}

pub(super) unsafe fn add(parent: HMENU) -> bool {
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return false;
    }
    for (index, choice) in ThemeChoice::ALL.into_iter().enumerate() {
        if (matches!(
            choice,
            ThemeChoice::KernPaper | ThemeChoice::Light | ThemeChoice::Custom
        ) && AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null()) == 0)
            || AppendMenuW(
                menu,
                MF_STRING,
                FIRST + index,
                wide(choice.label()).as_ptr(),
            ) == 0
        {
            DestroyMenu(menu);
            return false;
        }
    }
    if AppendMenuW(
        menu,
        MF_STRING,
        IMPORT,
        wide("&Import Theme JSON…").as_ptr(),
    ) == 0
        || AppendMenuW(
            parent,
            MF_POPUP,
            menu as usize,
            wide("Color &Theme").as_ptr(),
        ) == 0
    {
        DestroyMenu(menu);
        return false;
    }
    true
}

pub(super) unsafe fn state(editor: HWND, menu: HMENU) {
    if GetMenuState(menu, FIRST as u32, MF_BYCOMMAND) == u32::MAX {
        return;
    }
    if let Some(theme) = with_host(editor, |h| h.app.config().theme) {
        if let Some(index) = ThemeChoice::ALL.iter().position(|&choice| choice == theme) {
            CheckMenuRadioItem(
                menu,
                FIRST as u32,
                (IMPORT - 1) as u32,
                (FIRST + index) as u32,
                MF_BYCOMMAND,
            );
        }
    }
}

fn read_theme(path: &Path) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| {
            file.take(CustomTheme::MAX_BYTES as u64 + 1)
                .read_to_end(&mut bytes)
        })
        .map_err(|error| format!("Could not read {}. {error}", path.display()))?;
    Ok(bytes)
}

pub(super) unsafe fn command(editor: HWND, id: usize) -> bool {
    if !(FIRST..=IMPORT).contains(&id) {
        return false;
    }
    apply(
        editor,
        frame::owner(editor),
        ThemeChoice::ALL.get(id - FIRST).copied(),
    );
    true
}

pub(super) unsafe fn apply(editor: HWND, owner: HWND, choice: Option<ThemeChoice>) {
    let Some(imported) = with_host(editor, |h| h.app.config().custom_theme.is_some()) else {
        return;
    };
    if let Some(theme) = choice.filter(|c| *c != ThemeChoice::Custom || imported) {
        if let Some(mut config) = with_host(editor, |h| h.app.config().clone()) {
            config.theme = theme;
            dispatch(editor, Event::SettingsChanged(config));
        }
    } else {
        // File pickers run a nested message loop. No borrowed host or stale
        // settings snapshot may survive the dialog.
        let picked = pick_for(
            editor,
            owner,
            "Import Kern Theme",
            &wide("Kern theme (*.json)\0*.json\0All files (*.*)\0*.*\0"),
        );
        let result = picked
            .and_then(|path| path.map(|p| read_theme(&p)).transpose())
            .and_then(|bytes| match bytes {
                Some(bytes) => {
                    with_host(editor, |h| CustomTheme::import(&bytes, h.app.config())).transpose()
                }
                None => Ok(None),
            });
        match result {
            Ok(Some(config)) => dispatch(editor, Event::SettingsChanged(config)),
            Ok(None) => {}
            Err(message) => warning_box(owner, &message),
        }
    }
}
