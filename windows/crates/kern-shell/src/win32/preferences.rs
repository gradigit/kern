//! Modeless native preferences. Each edit starts with the current active
//! document's settings. No host borrow spans a call to a Windows control.
use super::*;
use crate::{CheckboxHitTarget, TaskRendering, ThemeChoice};
use std::cell::Cell;
use windows_sys::Win32::{
    Graphics::Gdi::{
        EnumFontFamiliesExW, GetDC, ReleaseDC, DEFAULT_CHARSET, LOGFONTW, TEXTMETRICW,
    },
    UI::{
        Controls::{TBM_SETPOS, TBM_SETRANGE, TB_THUMBTRACK},
        Input::KeyboardAndMouse::EnableWindow,
        WindowsAndMessaging::{
            CreateDialogParamW, GetDlgItem, GetParent, IsChild, IsDialogMessageW, IsWindow,
            PostMessageW, SendMessageW, SetDlgItemTextW, SetForegroundWindow, BM_GETCHECK,
            BM_SETCHECK, CBN_KILLFOCUS, CBN_SELCHANGE, CB_ADDSTRING, CB_FINDSTRINGEXACT,
            CB_GETCURSEL, CB_GETLBTEXT, CB_GETLBTEXTLEN, CB_LIMITTEXT, CB_SETCURSEL, EN_KILLFOCUS,
            LBN_SELCHANGE, LB_ADDSTRING, LB_GETCURSEL, LB_SETCURSEL, SW_HIDE, WM_ACTIVATE,
            WM_HSCROLL, WM_INITDIALOG, WM_NCDESTROY, WM_SETREDRAW,
        },
    },
};

thread_local! {
    static DIALOG: Cell<HWND> = const { Cell::new(ptr::null_mut()) };
}

const PAGES: &[(&str, std::ops::RangeInclusive<i32>)] = &[
    ("Appearance", 2300..=2317),
    ("Editing", 2400..=2412),
    ("Attachments", 2500..=2510),
    ("Markdown export", 2600..=2607),
    ("Startup", 2700..=2701),
];

// TBM_GETPOS is the WM_USER alias omitted by windows-sys.
const TBM_GETPOS: u32 = windows_sys::Win32::UI::WindowsAndMessaging::WM_USER;
const NAV: i32 = 2201;
const NOTE: i32 = 2202;
const RESET: i32 = 2203;
const THEME: i32 = 2301;
const IMPORT: i32 = 2302;
const FACE: i32 = 2304;
const CHOOSE: i32 = 2305;
const SIZE: i32 = 2307;
const COLUMN: i32 = 2309;
const WIDTH: i32 = 2311;
const WIDTH_LABEL: i32 = 2312;
const SIDEBAR: i32 = 2313;
const DESIGN: i32 = 2315;
const CLEAR_THEME: i32 = 2316;
// The typed text can differ from the currently selected combo row.
const TYPED_FACE: i32 = -2;
const VIEW: i32 = 2401;
const TABS: i32 = 2403;
const TASKS: i32 = 2405;
const HIT: i32 = 2407;
const ORDERED: i32 = 2408;
const HEADINGS: i32 = 2409;
const AUTOSAVE: i32 = 2410;
const KEEP_RUNNING: i32 = 2700;
const WIDE_TABLES: i32 = 2411;
const SPELLCHECK: i32 = 2412;
const REMOTE: i32 = 2500;
const MERMAID: i32 = 2503;
const CLI: i32 = 2505;
const PUPPETEER: i32 = 2507;
const NPX: i32 = 2508;
const CLEAR: i32 = 2509;
const STATUS: i32 = 2510;
const DIALECT: i32 = 2601;
const EXTENSIONS: i32 = 2603;
const NUMBERING: i32 = 2605;
const CACHE_CLEARED: u32 = windows_sys::Win32::UI::WindowsAndMessaging::WM_APP + 39;

pub(super) unsafe fn translate(message: &MSG) -> bool {
    let dialog = DIALOG.get();
    !dialog.is_null()
        && (message.hwnd == dialog || IsChild(dialog, message.hwnd) != 0)
        && IsDialogMessageW(dialog, message) != 0
}

pub(super) unsafe fn open(editor: HWND) {
    let current = DIALOG.get();
    if !current.is_null() {
        SetForegroundWindow(current);
        return;
    }
    let window = frame::owner(editor);
    let dialog = CreateDialogParamW(
        GetModuleHandleW(ptr::null()),
        220usize as *const u16,
        window,
        Some(dialog_proc),
        0,
    );
    if dialog.is_null() {
        warning_box(window, "Windows could not open Kern Settings.");
        return;
    }
    DIALOG.set(dialog);
    ShowWindow(dialog, SW_SHOW);
}

unsafe fn page(dialog: HWND, selection: usize) {
    for (i, (_, ids)) in PAGES.iter().enumerate() {
        for id in ids.clone() {
            ShowWindow(
                GetDlgItem(dialog, id),
                if selection == i { SW_SHOW } else { SW_HIDE },
            );
        }
    }
}

unsafe fn send(dialog: HWND, id: i32, msg: u32, wp: usize, lp: isize) -> isize {
    SendMessageW(GetDlgItem(dialog, id), msg, wp, lp)
}

unsafe fn options(dialog: HWND, id: i32, labels: &[&str]) {
    for label in labels {
        send(dialog, id, CB_ADDSTRING, 0, wide(label).as_ptr() as isize);
    }
}

unsafe fn select_label(dialog: HWND, id: i32, label: &str) {
    let label = wide(label);
    let mut row = send(
        dialog,
        id,
        CB_FINDSTRINGEXACT,
        usize::MAX,
        label.as_ptr() as isize,
    );
    if row < 0 {
        row = send(dialog, id, CB_ADDSTRING, 0, label.as_ptr() as isize);
    }
    send(dialog, id, CB_SETCURSEL, row as usize, 0);
}

unsafe fn text(dialog: HWND, id: i32) -> String {
    // CBN_SELCHANGE can be delivered before the combo updates the
    // static text. Read the selected row from its actual list.
    let row = send(dialog, id, CB_GETCURSEL, 0, 0);
    if row < 0 {
        return String::new();
    }
    let n = send(dialog, id, CB_GETLBTEXTLEN, row as usize, 0);
    if n <= 0 {
        return String::new();
    }
    let mut buffer = vec![0u16; n as usize + 1];
    let used = send(
        dialog,
        id,
        CB_GETLBTEXT,
        row as usize,
        buffer.as_mut_ptr() as isize,
    );
    String::from_utf16_lossy(&buffer[..used.max(0) as usize])
}

unsafe fn font_list(dialog: HWND) {
    unsafe extern "system" fn add(
        font: *const LOGFONTW,
        _: *const TEXTMETRICW,
        _: u32,
        lp: LPARAM,
    ) -> i32 {
        let face = &(*font).lfFaceName;
        let end = face.iter().position(|&c| c == 0).unwrap_or(face.len());
        if end != 0 && face[0] != b'@' as u16 {
            let list = &mut *(lp as *mut Vec<String>);
            list.push(String::from_utf16_lossy(&face[..end]));
        }
        1
    }
    let mut list = Vec::<String>::new();
    let dc = GetDC(dialog);
    if !dc.is_null() {
        let font = LOGFONTW {
            lfCharSet: DEFAULT_CHARSET,
            ..Default::default()
        };
        EnumFontFamiliesExW(dc, &font, Some(add), (&raw mut list) as isize, 0);
        ReleaseDC(dialog, dc);
    }
    list.sort_by_cached_key(|face| face.to_lowercase());
    list.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    options(dialog, FACE, &[crate::config::SYSTEM_FONT]);
    // Include the Mac choices even on Windows installations where these
    // families are unavailable. A later install activates the preference.
    for preset in [
        "SF Pro Text",
        "Inter",
        "JetBrains Mono",
        "Fira Code",
        "Menlo",
        "Source Serif 4",
        "Atkinson Hyperlegible",
    ] {
        if !list.iter().any(|name| name.eq_ignore_ascii_case(preset)) {
            options(dialog, FACE, &[preset]);
        }
    }
    send(dialog, FACE, CB_LIMITTEXT, 31, 0);
    for face in list {
        options(dialog, FACE, &[&face]);
    }
}

unsafe fn initialize(dialog: HWND) {
    for id in [CLI, PUPPETEER] {
        send(
            dialog,
            id,
            windows_sys::Win32::UI::Controls::EM_SETLIMITTEXT,
            0,
            0,
        );
    }
    for (name, _) in PAGES {
        send(dialog, NAV, LB_ADDSTRING, 0, wide(name).as_ptr() as isize);
    }
    send(dialog, NAV, LB_SETCURSEL, 0, 0);
    for theme in ThemeChoice::ALL {
        options(dialog, THEME, &[theme.label()]);
    }
    font_list(dialog);
    options(
        dialog,
        DESIGN,
        &["System", "Rounded", "Serif", "Monospaced"],
    );
    options(
        dialog,
        DIALECT,
        &["GitHub Flavored Markdown", "Kern Markdown"],
    );
    options(dialog, EXTENSIONS, &["Preserve", "Portable", "Lint"]);
    options(
        dialog,
        NUMBERING,
        &["Sequential (GFM)", "Keep typed numbers"],
    );
    for n in crate::MIN_FONT_SIZE as usize..=crate::MAX_FONT_SIZE as usize {
        options(dialog, SIZE, &[&format!("{n} px")]);
    }
    options(
        dialog,
        MERMAID,
        &[
            "Rich (native)",
            "ASCII (text)",
            "Auto",
            "Official External (cached)",
        ],
    );
    options(dialog, COLUMN, &["Full width", "Centered"]);
    send(dialog, WIDTH, TBM_SETRANGE, 1, 42 << 16);
    options(
        dialog,
        VIEW,
        &["Rendered", "Hybrid (reveal at caret)", "Markdown source"],
    );
    for n in crate::MIN_TAB_WIDTH..=crate::MAX_TAB_WIDTH {
        options(
            dialog,
            TABS,
            &[&format!("{n} column{}", if n == 1 { "" } else { "s" })],
        );
    }
    options(
        dialog,
        TASKS,
        &["Checkbox only (GFM)", "Bullet and checkbox (Kern)"],
    );
    options(dialog, HIT, &["Checkbox only", "Whole marker"]);
    page(dialog, 0);
    refresh(dialog);
}

unsafe fn refresh(dialog: HWND) {
    let Some(editor) = frame::active(GetParent(dialog)) else {
        return;
    };
    let Some((c, read_only)) = with_host(editor, |h| {
        (h.app.config().clone(), h.app.config_read_only())
    }) else {
        return;
    };
    for (id, selected) in [
        (
            THEME,
            ThemeChoice::ALL
                .iter()
                .position(|v| *v == c.theme)
                .unwrap_or_default(),
        ),
        (COLUMN, usize::from(c.readable_width.is_some())),
        (
            VIEW,
            if c.source_mode {
                2
            } else {
                usize::from(c.reveal_syntax)
            },
        ),
        (TABS, c.tab_width - crate::MIN_TAB_WIDTH),
        (MERMAID, c.mermaid_mode as usize),
        (DIALECT, c.export_dialect as usize),
        (EXTENSIONS, c.gfm_extension_export_strategy as usize),
        (NUMBERING, c.ordered_list_numbering as usize),
        (TASKS, usize::from(c.task_rendering == TaskRendering::Kern)),
        (
            HIT,
            usize::from(c.checkbox_hit_target == CheckboxHitTarget::Marker),
        ),
    ] {
        send(dialog, id, CB_SETCURSEL, selected, 0);
    }
    for (id, value) in [
        (CLI, &c.official_mermaid.command),
        (PUPPETEER, &c.official_mermaid.puppeteer_config_file),
    ] {
        if links::field(dialog, id).as_ref() != Some(value) {
            SetDlgItemTextW(dialog, id, wide(value).as_ptr());
        }
    }
    for id in [2602, EXTENSIONS, 2607] {
        EnableWindow(
            GetDlgItem(dialog, id),
            (c.export_dialect == crate::ExportDialect::Gfm) as i32,
        );
    }
    send(dialog, DESIGN, CB_SETCURSEL, c.font_design as usize, 0);
    EnableWindow(
        GetDlgItem(dialog, CLEAR_THEME),
        i32::from(c.custom_theme.is_some()),
    );
    select_label(dialog, FACE, &c.font_family);
    select_label(dialog, SIZE, &format!("{} px", c.font_size));
    let width = c.readable_width.unwrap_or(f32::from(c.centered_width));
    let tick = ((width.clamp(560., 1400.) - 560.) / 20.).round() as isize;
    send(dialog, WIDTH, TBM_SETPOS, 1, tick);
    for id in [2310, WIDTH, WIDTH_LABEL] {
        EnableWindow(GetDlgItem(dialog, id), c.readable_width.is_some() as i32);
    }
    SetDlgItemTextW(dialog, WIDTH_LABEL, wide(&format!("{width} px")).as_ptr());
    for (id, checked) in [
        (SIDEBAR, c.heading_outline),
        (AUTOSAVE, c.autosave),
        (KEEP_RUNNING, c.keep_running),
        (REMOTE, c.remote_images),
        (NPX, c.official_mermaid.use_npx),
        (ORDERED, c.ordered_tasks),
        (HEADINGS, c.heading_checkboxes),
        (WIDE_TABLES, c.horizontal_tables),
        (SPELLCHECK, c.spellcheck),
    ] {
        send(dialog, id, BM_SETCHECK, checked as usize, 0);
    }
    EnableWindow(GetDlgItem(dialog, KEEP_RUNNING), i32::from(!read_only));
    let note = if read_only {
        "Read-only settings. Changes apply until you exit.".to_owned()
    } else if let Some(name) = c
        .custom_theme
        .as_deref()
        .and_then(crate::CustomTheme::name)
        .filter(|_| c.theme == ThemeChoice::Custom)
    {
        format!(
            "Custom theme   {}",
            name.chars().take(48).collect::<String>().replace('&', "&&")
        )
    } else if c.font_family != crate::config::SYSTEM_FONT
        && send(dialog, NAV, LB_GETCURSEL, 0, 0) == 0
    {
        "Font design applies if the selected family is unavailable.".to_owned()
    } else {
        "Changes apply to all windows.".to_owned()
    };
    SetDlgItemTextW(dialog, NOTE, wide(&note).as_ptr());
}

unsafe fn changed(dialog: HWND, id: i32) {
    let Some(editor) = frame::active(GetParent(dialog)) else {
        return;
    };
    let Some(mut config) = with_host(editor, |host| host.app.config().clone()) else {
        return;
    };
    let row = || send(dialog, id, CB_GETCURSEL, 0, 0) as usize;
    let previous = config.keep_running;
    let checked = || send(dialog, id, BM_GETCHECK, 0, 0) == 1;
    match id {
        THEME | IMPORT => {
            let theme = (id == THEME)
                .then(|| ThemeChoice::ALL.get(row()).copied())
                .flatten();
            appearance::apply(editor, dialog, theme);
            if IsWindow(dialog) != 0 {
                refresh(dialog);
            }
            return;
        }
        CHOOSE => {
            typography::choose_for(editor, dialog);
            if IsWindow(dialog) != 0 {
                refresh(dialog);
            }
            return;
        }
        RESET => {
            config = Config {
                recent_files: config.recent_files,
                ..Default::default()
            }
        }
        FACE => config.font_family = text(dialog, id),
        TYPED_FACE => {
            let Some(face) = links::field(dialog, FACE) else {
                return;
            };
            let face = face.trim();
            let face = if face.is_empty() {
                crate::config::SYSTEM_FONT
            } else {
                face
            };
            if face == config.font_family {
                return;
            }
            config.font_family = face.to_owned();
        }
        DESIGN => {
            config.font_design = match row() {
                1 => crate::FontDesign::Rounded,
                2 => crate::FontDesign::Serif,
                3 => crate::FontDesign::Monospaced,
                _ => crate::FontDesign::System,
            }
        }
        CLEAR_THEME => {
            config.custom_theme = None;
            if config.theme == ThemeChoice::Custom {
                config.theme = ThemeChoice::System;
            }
        }
        SIZE => {
            let label = text(dialog, id);
            let Some(n) = label.strip_suffix(" px").and_then(|v| v.parse().ok()) else {
                return;
            };
            config.font_size = n;
        }
        COLUMN => config.readable_width = (row() == 1).then_some(config.centered_width as f32),
        WIDTH => {
            if config.readable_width.is_none() {
                return;
            }
            config.centered_width = 560 + 20 * send(dialog, WIDTH, TBM_GETPOS, 0, 0) as u16;
            config.readable_width = Some(f32::from(config.centered_width));
        }
        SIDEBAR => config.heading_outline = checked(),
        VIEW => {
            let n = row();
            config.source_mode = n == 2;
            config.reveal_syntax = n == 1;
        }
        TABS => config.tab_width = crate::MIN_TAB_WIDTH.saturating_add(row()),
        TASKS => {
            config.task_rendering = if row() == 0 {
                TaskRendering::Gfm
            } else {
                TaskRendering::Kern
            }
        }
        HIT => {
            config.checkbox_hit_target = if row() == 0 {
                CheckboxHitTarget::Glyph
            } else {
                CheckboxHitTarget::Marker
            }
        }
        ORDERED => config.ordered_tasks = checked(),
        HEADINGS => config.heading_checkboxes = checked(),
        WIDE_TABLES => config.horizontal_tables = checked(),
        SPELLCHECK => config.spellcheck = checked(),
        AUTOSAVE => config.autosave = checked(),
        KEEP_RUNNING => config.keep_running = checked(),
        REMOTE => config.remote_images = checked(),
        CLI | PUPPETEER => {
            let options = &mut config.official_mermaid;
            let (Some(command), Some(puppeteer)) =
                (links::field(dialog, CLI), links::field(dialog, PUPPETEER))
            else {
                return;
            };
            let command = command.trim();
            let puppeteer = puppeteer.trim();
            if command == options.command && puppeteer == options.puppeteer_config_file {
                return;
            }
            command.clone_into(&mut options.command);
            puppeteer.clone_into(&mut options.puppeteer_config_file);
        }
        NPX => config.official_mermaid.use_npx = checked(),
        CLEAR => {
            EnableWindow(GetDlgItem(dialog, CLEAR), 0);
            SetDlgItemTextW(dialog, STATUS, wide("Clearing cached diagrams...").as_ptr());
            let handle = dialog as usize;
            // Only the disk cache is cleared. Existing previews remain visible.
            let result = std::thread::Builder::new()
                .name("kern-clear-diagrams".into())
                .spawn(move || {
                    let count = crate::image::official::clear(&config.official_mermaid).ok();
                    PostMessageW(
                        handle as HWND,
                        CACHE_CLEARED,
                        count.unwrap_or(usize::MAX),
                        0,
                    );
                });
            if result.is_err() {
                PostMessageW(dialog, CACHE_CLEARED, usize::MAX, 0);
            }
            return;
        }
        DIALECT => {
            config.export_dialect = if row() == 1 {
                crate::ExportDialect::Kern
            } else {
                crate::ExportDialect::Gfm
            }
        }
        EXTENSIONS => {
            config.gfm_extension_export_strategy = match row() {
                1 => crate::ExtensionExport::Portable,
                2 => crate::ExtensionExport::Lint,
                _ => crate::ExtensionExport::Preserve,
            }
        }
        NUMBERING => {
            config.ordered_list_numbering = if row() == 1 {
                crate::OrderedNumbering::PreserveTyped
            } else {
                crate::OrderedNumbering::GfmDefault
            }
        }
        MERMAID => {
            config.mermaid_mode = match row() {
                1 => crate::MermaidMode::Ascii,
                2 => crate::MermaidMode::Auto,
                3 => crate::MermaidMode::OfficialExternal,
                _ => crate::MermaidMode::Rich,
            }
        }
        _ => return,
    }
    if config.keep_running != previous {
        if with_host(editor, |h| h.app.config_read_only()) != Some(false) {
            config.keep_running = previous;
        } else if let Err(e) = frame::background::change(&config) {
            warning_box(
                dialog,
                &format!("Could not change background startup.\n\n{e}"),
            );
            if IsWindow(dialog) != 0 {
                refresh(dialog);
            }
            return;
        }
    }
    if config.keep_running != previous {
        // change() committed both the shell link and the preferences.
        // Update every tab without writing the same file again.
        frame::settings(ptr::null_mut(), &config);
    } else {
        dispatch(editor, Event::SettingsChanged(config));
    }
    if IsWindow(dialog) != 0 {
        refresh(dialog);
    }
}

unsafe extern "system" fn dialog_proc(dialog: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> isize {
    match msg {
        WM_INITDIALOG => {
            initialize(dialog);
            1
        }
        WM_NCDESTROY => {
            if DIALOG.get() == dialog {
                DIALOG.set(ptr::null_mut());
            }
            0
        }
        WM_ACTIVATE if wp & 0xffff != 0 && DIALOG.get() == dialog => {
            refresh(dialog);
            0
        }
        CACHE_CLEARED => {
            let note = match wp {
                usize::MAX => "Could not clear the diagram cache.".to_string(),
                1 => "Removed one cached diagram.".to_string(),
                n => format!("Removed {n} cached diagrams."),
            };
            SetDlgItemTextW(dialog, STATUS, wide(&note).as_ptr());
            EnableWindow(GetDlgItem(dialog, CLEAR), 1);
            1
        }
        WM_CLOSE => {
            changed(dialog, TYPED_FACE);
            changed(dialog, CLI);
            DestroyWindow(dialog);
            1
        }
        WM_HSCROLL if lp as HWND == GetDlgItem(dialog, WIDTH) => {
            if wp as u16 as u32 == TB_THUMBTRACK {
                let width = 560 + (wp >> 16) * 20;
                SetDlgItemTextW(dialog, WIDTH_LABEL, wide(&format!("{width} px")).as_ptr());
            } else {
                changed(dialog, WIDTH);
            }
            1
        }
        WM_COMMAND => {
            let id = (wp & 0xffff) as i32;
            let code = (wp >> 16) as u32;
            match id {
                1 | 2 => {
                    if id == 1 {
                        changed(dialog, TYPED_FACE);
                        changed(dialog, CLI);
                    }
                    DestroyWindow(dialog);
                }
                NAV if code == LBN_SELCHANGE => {
                    let n = send(dialog, NAV, LB_GETCURSEL, 0, 0) as usize;
                    if n < PAGES.len() {
                        SendMessageW(dialog, WM_SETREDRAW, 0, 0);
                        page(dialog, n);
                        refresh(dialog);
                        SendMessageW(dialog, WM_SETREDRAW, 1, 0);
                        InvalidateRect(dialog, ptr::null(), 1);
                    }
                }
                FACE if code == CBN_KILLFOCUS => changed(dialog, TYPED_FACE),
                THEME | FACE | SIZE | DESIGN | COLUMN | VIEW | TABS | TASKS | HIT | MERMAID
                | DIALECT | EXTENSIONS | NUMBERING
                    if code == CBN_SELCHANGE =>
                {
                    changed(dialog, id)
                }
                CLI | PUPPETEER if code == EN_KILLFOCUS => changed(dialog, id),
                CHOOSE | IMPORT | CLEAR_THEME | KEEP_RUNNING | SIDEBAR | ORDERED | HEADINGS
                | WIDE_TABLES | SPELLCHECK | AUTOSAVE | REMOTE | RESET | NPX | CLEAR
                    if code == 0 =>
                {
                    changed(dialog, id)
                }
                _ => return 0,
            }
            1
        }
        _ => 0,
    }
}
