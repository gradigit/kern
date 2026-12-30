//! One top-level Windows frame per window. Each tab is a real child editor,
//! retaining its App, IME, find controls, accessibility provider and file
//! watcher. Only the visible editor keeps a full-size drawing surface.
use super::*;
use crate::desktop::{group::Group, WindowCommand};
use std::cell::{Cell, RefCell};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, COLOR_WINDOW, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows_sys::Win32::UI::{
    Controls::{
        InitCommonControlsEx, ICC_BAR_CLASSES, ICC_LISTVIEW_CLASSES, ICC_TAB_CLASSES,
        INITCOMMONCONTROLSEX, NMHDR, TCN_SELCHANGE,
    },
    Input::KeyboardAndMouse::{VK_F1, VK_F24},
    WindowsAndMessaging::{
        GetAncestor, GetWindowPlacement, IsIconic, IsZoomed, SendMessageW, SetForegroundWindow,
        SetParent, SetWindowPlacement, GA_ROOT, GWL_STYLE, IDC_ARROW, SWP_FRAMECHANGED, SW_HIDE,
        SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, WINDOWPLACEMENT, WM_MOVE, WM_NCDESTROY, WM_NOTIFY,
        WM_SETTINGCHANGE, WM_SYSCOLORCHANGE, WM_THEMECHANGED, WS_CHILD, WS_CLIPSIBLINGS,
    },
};

pub(super) mod background;
mod session;
pub(super) mod sidebar;
pub(super) mod strip;

const DOCUMENT: &str = "KernDocumentWindow";
const WINDOW: &str = "KernShellWindow";

thread_local! {
    // All frames and all their children live on the same UI thread. Take
    // only snapshots of handles across Windows calls that can deliver messages.
    static WINDOWS: RefCell<Vec<HWND>> = const { RefCell::new(Vec::new()) };
    // The foreground launch and its first editor share one disk read.
    static FIRST_SETTINGS: Cell<Option<crate::config::LoadedConfig>> = const {Cell::new(None)};
}

pub(super) fn document_settings() -> crate::config::LoadedConfig {
    FIRST_SETTINGS.take().unwrap_or_else(|| {
        config_path()
            .map(|path| Config::load(&path))
            .unwrap_or_default()
    })
}

#[derive(Default)]
struct Frame {
    group: Group<HWND>,
    #[cfg(feature = "uia")]
    destroyed: bool,
    strip: Option<strip::Strip>,
    sidebar: Option<sidebar::Sidebar>,
    sidebar_width: Option<i32>,
    closing: bool,
    shutdown_reason: bool,
    approved: Option<HWND>,
    normal: Option<(isize, WINDOWPLACEMENT)>,
}

unsafe fn with_frame<T>(window: HWND, f: impl FnOnce(&mut Frame) -> T) -> Option<T> {
    if window.is_null() {
        return None;
    }
    let p = GetWindowLongPtrW(window, GWLP_USERDATA) as *mut Frame;
    if p.is_null() {
        return None;
    }
    Some(f(&mut *p))
}

fn windows() -> Vec<HWND> {
    WINDOWS.with(|w| w.borrow().clone())
}

pub(super) unsafe fn active(window: HWND) -> Option<HWND> {
    with_frame(window, |f| f.group.active()).flatten()
}

/// Owner for modal controls and dialogs in both real and private windows.
pub(super) unsafe fn owner(editor: HWND) -> HWND {
    let root = GetAncestor(editor, GA_ROOT);
    if root.is_null() {
        editor
    } else {
        root
    }
}

pub(super) unsafe fn closing(editor: HWND) -> bool {
    let window = owner(editor);
    window != editor && with_frame(window, |f| f.closing) == Some(true)
}

pub(super) unsafe fn managed(editor: HWND) -> bool {
    owner(editor) != editor
}

pub(super) unsafe fn run(paths: impl Iterator<Item = PathBuf>) {
    let instance = GetModuleHandleW(ptr::null());
    let icon = LoadIconW(instance, IDI_KERN as *const u16);
    let class = wide(WINDOW);
    let document = wide(DOCUMENT);
    let outer = WNDCLASSW {
        lpfnWndProc: Some(frame_proc),
        hInstance: instance,
        hIcon: icon,
        hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
        hbrBackground: (COLOR_WINDOW as usize + 1) as _,
        lpszClassName: class.as_ptr(),
        ..WNDCLASSW::default()
    };
    let inner = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
        lpfnWndProc: Some(wndproc),
        hInstance: instance,
        hCursor: LoadCursorW(ptr::null_mut(), IDC_IBEAM),
        lpszClassName: document.as_ptr(),
        ..WNDCLASSW::default()
    };
    if RegisterClassW(&outer) == 0 || RegisterClassW(&inner) == 0 {
        message_box(ptr::null_mut(), "Kern could not register its window class.");
        return;
    }
    InitCommonControlsEx(&INITCOMMONCONTROLSEX {
        dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: ICC_TAB_CLASSES | ICC_LISTVIEW_CLASSES | ICC_BAR_CLASSES,
    });
    let paths = paths.collect::<Vec<_>>();
    let settings = document_settings();
    let login = paths.len() == 1 && paths[0].as_os_str() == background::LOGIN_ARGUMENT;
    let launch =
        background::launch(&paths, login, settings.config.keep_running).unwrap_or_else(|e| {
            warning_box(
                ptr::null_mut(),
                &format!("Could not start Kern in the background.\n\n{e}"),
            );
            background::Launch::Normal
        });
    match launch {
        background::Launch::Forwarded => return,
        background::Launch::Hidden => {}
        background::Launch::Normal => {
            FIRST_SETTINGS.set(Some(settings));
            let Some(window) = create(ptr::null_mut(), None) else {
                background::stop();
                return;
            };
            for path in paths {
                if !login {
                    open(window, path);
                }
            }
        }
    }
    let mut message = MSG::default();
    while GetMessageW(&mut message, ptr::null_mut(), 0, 0) > 0 {
        #[cfg(feature = "uia")]
        crate::uia::deliver();
        if preferences::translate(&message) {
            continue;
        }
        if message.message == WM_KEYDOWN {
            let key = message.wParam as u16;
            if window_key(message.hwnd, key) {
                continue;
            }
            if matches!(key, VK_UP | VK_DOWN | VK_HOME | VK_END | VK_PRIOR | VK_NEXT) {
                let window = owner(message.hwnd);
                if WINDOWS.with(|w| w.borrow().contains(&window))
                    && sidebar::browse(window, &message)
                {
                    continue;
                }
            }
        }
        TranslateMessage(&message);
        DispatchMessageW(&message);
    }
    background::stop();
}

// Intercept tab commands before TranslateMessage even when an EDIT field
// has focus. AltGr text and ordinary Tab stay with the focused control.
unsafe fn window_key(control: HWND, vk: u16) -> bool {
    let mods = modifiers();
    let action = if (VK_F1..=VK_F24).contains(&vk) {
        let Some(action) = crate::desktop::function_shortcut((vk - VK_F1 + 1) as u8, mods) else {
            return false;
        };
        action
    } else {
        if !mods.ctrl || mods.alt {
            return false;
        }
        let Some(key) = key_from_vk(vk, mods) else {
            return false;
        };
        let event = KeyEvent {
            key,
            modifiers: mods,
        };
        let Some(action) = crate::desktop::shortcut(event) else {
            let window = owner(control);
            if shell_shortcut(event).is_some()
                && WINDOWS.with(|w| w.borrow().contains(&window))
                && sidebar::is_list(window, control)
            {
                if let Some(editor) = active(window) {
                    SetFocus(editor);
                    dispatch(editor, Event::Key(event));
                    return true;
                }
            }
            return false;
        };
        action
    };
    let window = owner(control);
    if !WINDOWS.with(|w| w.borrow().contains(&window)) {
        return false;
    }
    command(window, action);
    true
}

unsafe fn create(source: HWND, transfer: Option<HWND>) -> Option<HWND> {
    let window = CreateWindowExW(
        0,
        wide(WINDOW).as_ptr(),
        wide("Kern").as_ptr(),
        WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
        CW_USEDEFAULT,
        CW_USEDEFAULT,
        900,
        700,
        ptr::null_mut(),
        ptr::null_mut(),
        GetModuleHandleW(ptr::null()),
        ptr::null(),
    );
    if window.is_null() {
        message_box(source, "Kern could not create its window.");
        return None;
    }
    install_menu(window);
    DragAcceptFiles(window, 1);
    if let Some(editor) = transfer {
        // The destination exists before the source releases anything.
        typography::flush_zoom(editor);
        if SetParent(editor, window).is_null() {
            DestroyWindow(window);
            warning_box(source, "Windows could not move this tab.");
            return None;
        }
        with_frame(source, |f| f.group.remove(editor));
        with_frame(window, |f| f.group.push(editor));
        activate(source, None, true);
        activate(window, None, true);
    } else if new_tab(window).is_none() {
        DestroyWindow(window);
        message_box(source, "Kern could not create an editor.");
        return None;
    }
    ShowWindow(window, SW_SHOW);
    UpdateWindow(window);
    Some(window)
}

unsafe fn new_tab(window: HWND) -> Option<HWND> {
    let previous = active(window);
    if let Some(old) = previous {
        typography::flush_zoom(old);
    }
    let mut rect = RECT::default();
    GetClientRect(window, &mut rect);
    let editor = CreateWindowExW(
        0,
        wide(DOCUMENT).as_ptr(),
        ptr::null(),
        WS_CHILD | WS_CLIPSIBLINGS | WS_CLIPCHILDREN | WS_VSCROLL,
        0,
        0,
        rect.right,
        rect.bottom,
        window,
        ptr::null_mut(),
        GetModuleHandleW(ptr::null()),
        ptr::null(),
    );
    if editor.is_null() {
        return None;
    }
    with_frame(window, |f| f.group.push(editor));
    activate(window, previous, true);
    Some(editor)
}

unsafe fn documents(window: HWND) -> Vec<HWND> {
    with_frame(window, |f| f.group.items.clone()).unwrap_or_default()
}

pub(super) unsafe fn open_paths() -> Vec<PathBuf> {
    windows()
        .into_iter()
        .flat_map(|w| documents(w))
        .filter_map(|page| with_host(page, |h| h.app.path().map(Path::to_path_buf)).flatten())
        .collect()
}

fn normalized(path: &Path) -> PathBuf {
    if path.is_absolute() {
        return path.to_owned();
    }
    std::env::current_dir()
        .map(|cwd| cwd.join(path))
        .unwrap_or_else(|_| path.to_owned())
}

unsafe fn open(window: HWND, path: PathBuf) {
    open_target(window, normalized(&path), None);
}

pub(super) unsafe fn follow_document(editor: HWND, link: Box<crate::DocumentLink>) {
    if managed(editor) {
        open_target(owner(editor), normalized(link.path()), Some(link));
    } else {
        dispatch(editor, Event::FollowDocument(link));
    }
}

unsafe fn open_target(window: HWND, path: PathBuf, link: Option<Box<crate::DocumentLink>>) {
    let key = crate::config::recent_key(&path.to_string_lossy());
    for frame in windows() {
        for (i, editor) in documents(frame).into_iter().enumerate() {
            let same = with_host(editor, |h| {
                h.app
                    .path()
                    .is_some_and(|p| crate::config::recent_key(&p.to_string_lossy()) == key)
            });
            if same == Some(true) {
                select(frame, WindowCommand::Select(i));
                if IsIconic(frame) != 0 {
                    ShowWindow(frame, SW_RESTORE);
                }
                SetForegroundWindow(frame);
                if let Some(link) = link {
                    dispatch(editor, Event::FollowDocument(link));
                }
                return;
            }
        }
    }
    let Some(old) = active(window) else {
        return;
    };
    let reuse = with_host(old, |h| h.app.can_reuse_tab()) == Some(true);
    let editor = if reuse {
        old
    } else if let Some(new) = new_tab(window) {
        new
    } else {
        warning_box(window, "Kern could not create a new tab.");
        return;
    };
    match link {
        Some(link) => dispatch(editor, Event::FollowDocument(link)),
        None => dispatch(editor, Event::OpenPath(Some(path))),
    }
    if !reuse && with_host(editor, |h| h.app.path().is_none() && !h.app.is_dirty()) == Some(true) {
        close_tab(editor);
        if let Some(at) = documents(window).iter().position(|&other| other == old) {
            select(window, WindowCommand::Select(at));
        }
    }
}

pub(super) unsafe fn open_path(editor: HWND, path: Option<PathBuf>) {
    if !managed(editor) {
        dispatch(editor, Event::OpenPath(path));
    } else if let Some(path) = path {
        open(owner(editor), path);
    }
}

unsafe fn select(window: HWND, command: WindowCommand) {
    let previous = active(window);
    if let Some(next) = with_frame(window, |f| f.group.select(command)).flatten() {
        if Some(next) != previous {
            activate(window, previous, false);
        } else {
            SetFocus(next);
        }
    }
}

unsafe fn activate(window: HWND, previous: Option<HWND>, changed: bool) {
    let Some(current) = active(window) else {
        return;
    };
    if let Some(editor) = previous {
        typography::flush_zoom(editor);
        ShowWindow(editor, SW_HIDE);
        // A large monitor can mean tens of MiB per frame. Reuse the text
        // and layout caches, release pixels while a tab is hidden.
        with_host(editor, |h| {
            h.buffer = BackBuffer::new();
            h.text_target = None;
            h.table_target = None;
            h.last_double = None;
            h.surrogate = None;
        });
    }
    if changed {
        session::refresh(window);
        strip::sync(window);
    }
    strip::select(window);
    let dpi = GetDpiForWindow(window);
    if dpi != 0 && with_host(current, |h| h.app.dpi() != dpi) == Some(true) {
        change_dpi(current, dpi);
    }
    if let Some(palette) = with_host(current, |h| h.palette) {
        appearance::caption(window, palette);
    }
    sidebar::sync(window, current, true);
    layout(window);
    ShowWindow(current, SW_SHOW);
    if let Some(title) = with_host(current, |h| h.app.title()) {
        SetWindowTextW(window, wide(&title).as_ptr());
    }
    #[cfg(feature = "uia")]
    update_accessible_origin(current);
    SetFocus(current);
    find::sync(current, false);
    InvalidateRect(current, ptr::null(), 0);
}

pub(super) unsafe fn title_changed(editor: HWND, title: &str) {
    let window = owner(editor);
    if window == editor {
        return;
    }
    if active(window) == Some(editor) {
        SetWindowTextW(window, wide(title).as_ptr());
    }
    strip::retitle(window, editor, title);
    session::refresh(window);
}

unsafe fn layout(window: HWND) {
    let Some(editor) = active(window) else {
        return;
    };
    let mut r = RECT::default();
    if GetClientRect(window, &mut r) == 0 {
        return;
    }
    let top = strip::layout(window, r.right, r.bottom);
    let left = sidebar::layout(window, r.right, top, r.bottom);
    SetWindowPos(
        editor,
        ptr::null_mut(),
        left,
        top,
        (r.right - left).max(0),
        (r.bottom - top).max(0),
        SWP_NOZORDER | SWP_NOACTIVATE,
    );
}

pub(super) unsafe fn close_tab(editor: HWND) {
    let window = owner(editor);
    if editor == window {
        DestroyWindow(editor);
        return;
    }
    // The standard App close protocol has completed. During group
    // preflight this is approval only, until every other tab agrees.
    if with_frame(window, |f| {
        if f.closing {
            f.approved = Some(editor);
        }
        f.closing
    }) != Some(false)
    {
        return;
    }
    with_frame(window, |f| f.group.remove(editor));
    if active(window).is_none() {
        DestroyWindow(window);
    } else {
        DestroyWindow(editor);
        activate(window, None, true);
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Closing {
    Window,
    Others,
    Quit,
}

/// Resolve unsaved documents before destroying any control. A cancel, a
/// failed save, or a canceled Save As leaves the whole group available.
unsafe fn close_group(window: HWND, how: Closing) -> bool {
    let Some(original) = active(window) else {
        return true;
    };
    if with_frame(window, |f| std::mem::replace(&mut f.closing, true)) != Some(false) {
        return false;
    }
    let items = documents(window);
    let mut allow = true;
    let mut decisions = Vec::new();
    for (index, &editor) in items.iter().enumerate() {
        if how == Closing::Others && editor == original {
            continue;
        }
        typography::flush_zoom(editor);
        if with_host(editor, |h| h.app.is_dirty()) == Some(true) {
            select(window, WindowCommand::Select(index));
        }
        // Use the editor's usual close path, including pending settings,
        // autosave revocation, and generation checks during Save As.
        with_frame(window, |f| f.approved = None);
        dispatch(editor, Event::Close);
        if with_frame(window, |f| f.approved.take()).flatten() != Some(editor) {
            allow = false;
            break;
        }
        decisions.push((editor, stamp(editor)));
    }
    allow &= items == documents(window)
        && decisions
            .iter()
            .all(|(editor, mark)| stamp(*editor) == *mark);
    if let Some(at) = items.iter().position(|&item| item == original) {
        if !allow || how != Closing::Window {
            select(window, WindowCommand::Select(at));
        }
    }
    if allow && how == Closing::Others {
        for &editor in &items {
            if editor != original {
                with_frame(window, |f| f.group.remove(editor));
                DestroyWindow(editor);
            }
        }
        activate(window, None, true);
    }
    with_frame(window, |f| f.closing = false);
    if allow && how == Closing::Window {
        DestroyWindow(window);
    }
    allow
}

unsafe fn stamp(editor: HWND) -> Option<(u64, u64, bool)> {
    with_host(editor, |h| {
        (
            h.app.generation(),
            h.app.state().index().revision(),
            h.app.is_dirty(),
        )
    })
}

unsafe fn full_screen(window: HWND) {
    if let Some((style, placement)) = with_frame(window, |f| f.normal.take()).flatten() {
        SetWindowLongPtrW(window, GWL_STYLE, style);
        SetWindowPlacement(window, &placement);
        use windows_sys::Win32::UI::WindowsAndMessaging::{SWP_NOMOVE, SWP_NOSIZE};
        SetWindowPos(
            window,
            ptr::null_mut(),
            0,
            0,
            0,
            0,
            SWP_NOSIZE | SWP_NOMOVE | SWP_NOZORDER | SWP_FRAMECHANGED,
        );
        return;
    }
    let mut placement = WINDOWPLACEMENT {
        length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
        ..WINDOWPLACEMENT::default()
    };
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..MONITORINFO::default()
    };
    if GetWindowPlacement(window, &mut placement) == 0
        || GetMonitorInfoW(
            MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST),
            &mut info,
        ) == 0
    {
        return;
    }
    let normal = GetWindowLongPtrW(window, GWL_STYLE);
    with_frame(window, |f| f.normal = Some((normal, placement)));
    let r = info.rcMonitor;
    SetWindowLongPtrW(window, GWL_STYLE, normal & !(WS_OVERLAPPEDWINDOW as isize));
    SetWindowPos(
        window,
        ptr::null_mut(),
        r.left,
        r.top,
        r.right - r.left,
        r.bottom - r.top,
        SWP_NOZORDER | SWP_FRAMECHANGED,
    );
}

pub(super) unsafe fn command(window: HWND, action: WindowCommand) {
    if !WINDOWS.with(|w| w.borrow().contains(&window))
        || with_frame(window, |f| f.closing) != Some(false)
    {
        return;
    }
    let Some(editor) = active(window) else {
        return;
    };
    match action {
        WindowCommand::NewWindow => {
            typography::flush_zoom(editor);
            create(window, None);
        }
        WindowCommand::NewTab => {
            if new_tab(window).is_none() {
                warning_box(window, "Kern could not create a tab.");
            }
        }
        WindowCommand::Detach => {
            if documents(window).len() > 1 {
                create(window, Some(editor));
            }
        }
        WindowCommand::CloseTab => dispatch(editor, Event::Close),
        WindowCommand::CloseOthers => {
            close_group(window, Closing::Others);
        }
        WindowCommand::CloseWindow => {
            SendMessageW(window, WM_CLOSE, 0, 0);
        }
        WindowCommand::Minimize => {
            ShowWindow(window, SW_MINIMIZE);
        }
        WindowCommand::Maximize => {
            if with_frame(window, |f| f.normal.is_none()) == Some(true) {
                ShowWindow(
                    window,
                    if IsZoomed(window) != 0 {
                        SW_RESTORE
                    } else {
                        SW_MAXIMIZE
                    },
                );
            }
        }
        WindowCommand::CopyPath | WindowCommand::OpenFolder | WindowCommand::RevealFile => {
            if let Some(path) = with_host(editor, |h| h.app.path().map(Path::to_path_buf)).flatten()
            {
                file_action(window, action, &normalized(&path));
            }
        }
        WindowCommand::CyclePane => sidebar::cycle(window, editor),
        WindowCommand::Find(command) => dispatch(editor, Event::FindCommand(command)),
        WindowCommand::FullScreen => full_screen(window),
        WindowCommand::Next | WindowCommand::Previous | WindowCommand::Select(_) => {
            select(window, action)
        }
    }
}

/// Keep paths as native UTF-16 when talking to Explorer. Shell item IDs
/// avoid parsing command-line options or quoting paths with spaces.
unsafe fn file_action(window: HWND, action: WindowCommand, path: &Path) {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::{ILCreateFromPathW, ILFree, SHOpenFolderAndSelectItems};
    let as_wide = |path: &Path| {
        path.as_os_str()
            .encode_wide()
            .chain([0])
            .collect::<Vec<_>>()
    };
    let ok = match action {
        WindowCommand::CopyPath => set_clipboard(window, &path.to_string_lossy()),
        WindowCommand::OpenFolder => {
            let Some(dir) = path.parent() else {
                return;
            };
            (ShellExecuteW(
                window,
                wide("open").as_ptr(),
                as_wide(dir).as_ptr(),
                ptr::null(),
                ptr::null(),
                SW_SHOWNORMAL,
            ) as isize)
                > 32
        }
        WindowCommand::RevealFile => {
            let item = ILCreateFromPathW(as_wide(path).as_ptr());
            if item.is_null() {
                false
            } else {
                let status = SHOpenFolderAndSelectItems(item, 0, ptr::null(), 0);
                ILFree(item);
                status >= 0
            }
        }
        _ => return,
    };
    if !ok {
        let message = if action == WindowCommand::CopyPath {
            "Windows could not copy this path."
        } else {
            "Windows could not show this file in Explorer."
        };
        warning_box(window, message);
    }
}

pub(super) unsafe fn appearance_changed(editor: HWND, palette: Palette) {
    let window = owner(editor);
    if window != editor && active(window) == Some(editor) {
        appearance::caption(window, palette);
        sidebar::changed(editor);
    }
}

pub(super) unsafe fn settings(source: HWND, config: &Config) {
    // The APPDATA file belongs to the app. Do not let saving from a
    // different tab undo a theme change or resurrect forgotten recents.
    for window in windows() {
        for editor in documents(window) {
            if editor == source {
                continue;
            }
            #[cfg(feature = "uia")]
            let mut notification = None;
            let effects = with_host(editor, |h| {
                if h.app.config() == config {
                    return None;
                }
                let mut effects = h.app.handle(Event::SettingsChanged(config.clone()));
                #[cfg(feature = "uia")]
                {
                    notification = h.a11y.publish(&h.app);
                }
                effects.retain(|effect| !matches!(effect, Effect::SaveConfig(_)));
                Some(effects)
            })
            .flatten();
            if let Some(effects) = effects {
                #[cfg(feature = "uia")]
                if let Some(notification) = notification {
                    notification.defer();
                }
                typography::drop_pending(editor);
                apply_effects(editor, effects);
                if active(window) == Some(editor) {
                    find::sync(editor, false);
                    sidebar::changed(editor);
                }
            }
        }
    }
}

/// Read every dropped path before releasing HDROP. A malformed item must
/// never cause earlier files to be replaced.
pub(super) unsafe fn dropped_files(drop: HDROP) -> Vec<PathBuf> {
    let count = DragQueryFileW(drop, u32::MAX, ptr::null_mut(), 0);
    let mut paths = Vec::new();
    for index in 0..count {
        let len = DragQueryFileW(drop, index, ptr::null_mut(), 0);
        if !(1..=32767).contains(&len) {
            continue;
        }
        let mut data = vec![0u16; len as usize + 1];
        if DragQueryFileW(drop, index, data.as_mut_ptr(), len + 1) == len {
            if let Some(path) = path_from_buffer(&data) {
                paths.push(path);
            }
        }
    }
    paths
}

unsafe extern "system" fn frame_proc(
    window: HWND,
    message: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    if message == WM_CREATE {
        let state = Box::new(Frame::default());
        SetWindowLongPtrW(window, GWLP_USERDATA, Box::into_raw(state) as isize);
        WINDOWS.with(|w| w.borrow_mut().push(window));
        return 0;
    }
    if message == WM_DESTROY {
        session::clear(window);
        #[cfg(feature = "uia")]
        {
            with_frame(window, |f| f.destroyed = true);
            crate::uia::destroyed(window.cast());
        }
    }
    if message == WM_NCDESTROY {
        let p = GetWindowLongPtrW(window, GWLP_USERDATA) as *mut Frame;
        if !p.is_null() {
            SetWindowLongPtrW(window, GWLP_USERDATA, 0);
            drop(Box::from_raw(p));
            let last = WINDOWS.with(|w| {
                let mut frames = w.borrow_mut();
                frames.retain(|&h| h != window);
                frames.is_empty()
            });
            if last && !background::enabled() {
                PostQuitMessage(0);
            }
        }
        return DefWindowProcW(window, message, wp, lp);
    }
    let Some(editor) = active(window) else {
        return DefWindowProcW(window, message, wp, lp);
    };
    match message {
        // WS_CLIPCHILDREN leaves the gutter between the heading list
        // and the active page exposed, especially on a dark canvas.
        WM_ERASEBKGND if wp != 0 => {
            let mut rect = RECT::default();
            GetClientRect(window, &mut rect);
            if let Some(brush) = with_host(editor, |h| h.brushes.panel()) {
                FillRect(wp as HDC, &rect, brush);
                1
            } else {
                DefWindowProcW(window, message, wp, lp)
            }
        }
        WM_COMMAND => {
            let id = wp & 0xffff;
            if lp == 0 && id == crate::menu::ABOUT {
                about::show(window);
                return 0;
            }
            if lp == 0 && id == crate::menu::EXIT {
                background::quit();
                return 0;
            }
            if let Some(action) = strip::action(id) {
                command(window, action);
                return 0;
            }
            SendMessageW(editor, message, wp, lp)
        }
        WM_INITMENUPOPUP if lp >> 16 == 0 => {
            context::refresh(editor, wp as _);
            strip::menu_state(window, wp as _);
            appearance::state(editor, wp as _);
            0
        }
        WM_SETTINGCHANGE | WM_SYSCOLORCHANGE | WM_THEMECHANGED => {
            if message == WM_SETTINGCHANGE {
                wheel::settings_changed();
            }
            let palette = appearance::system(true);
            for page in documents(window) {
                if message == WM_SETTINGCHANGE {
                    caret::settings_changed(page);
                }
                if let Some(effects) = with_host(page, |h| h.app.set_system_palette(palette)) {
                    apply_effects(page, effects);
                }
            }
            DefWindowProcW(window, message, wp, lp)
        }
        WM_NOTIFY if lp != 0 => {
            let hdr = *(lp as *const NMHDR);
            if sidebar::is_list(window, hdr.hwndFrom) {
                return sidebar::notify(window, editor, hdr, lp);
            }
            if hdr.code == TCN_SELCHANGE && strip::is_control(window, hdr.hwndFrom) {
                if let Some(index) = strip::selected(hdr.hwndFrom) {
                    select(window, WindowCommand::Select(index));
                }
                return 0;
            }
            DefWindowProcW(window, message, wp, lp)
        }
        WM_DROPFILES => {
            let drop = wp as HDROP;
            let paths = dropped_files(drop);
            DragFinish(drop);
            for path in paths {
                open(window, path);
            }
            0
        }
        WM_SIZE => {
            if wp != SIZE_MINIMIZED as usize {
                layout(window);
            }
            0
        }
        WM_MOVE => {
            #[cfg(feature = "uia")]
            update_accessible_origin(editor);
            0
        }
        WM_DPICHANGED if lp != 0 => {
            let r = *(lp as *const RECT);
            SetWindowPos(
                window,
                ptr::null_mut(),
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
            let dpi = (wp & 0xffff) as u32;
            if dpi > 0 {
                change_dpi(editor, dpi);
                strip::sync(window);
                sidebar::sync(window, editor, true);
                layout(window);
            }
            0
        }
        windows_sys::Win32::UI::WindowsAndMessaging::WM_CTLCOLORSTATIC => {
            sidebar::color(editor, wp as HDC)
        }
        WM_SETCURSOR if wp == window as usize && sidebar::cursor(window) => 1,
        WM_SETFOCUS => {
            SetFocus(editor);
            0
        }
        WM_QUERYENDSESSION => isize::from(!session::refresh(window)),
        windows_sys::Win32::UI::WindowsAndMessaging::WM_ENDSESSION => {
            if wp != 0 {
                session::finish(window);
            }
            0
        }
        WM_CLOSE => {
            if with_frame(window, |f| f.closing) == Some(true) {
                return 0;
            }
            if with_frame(window, |f| f.group.items.len()) == Some(1) {
                typography::flush_zoom(editor);
                dispatch(editor, Event::Close);
            } else {
                close_group(window, Closing::Window);
            }
            0
        }
        #[cfg(feature = "uia")]
        WM_GETOBJECT
            if lp as i32 == crate::uia::root_object_id()
                && with_frame(window, |f| !f.destroyed) == Some(true) =>
        {
            update_accessible_origin(editor);
            let provider = with_host(editor, |host| host.a11y.root_provider(&host.app)).flatten();
            if let Some(provider) = provider {
                return crate::uia::return_root(window.cast(), wp, lp, &provider);
            }
            DefWindowProcW(window, message, wp, lp)
        }
        // The editor normally owns keyboard focus and mouse input. Pass
        // along direct messages to the frame from desktop automation too.
        WM_CHAR | WM_KEYDOWN | WM_CUT | WM_COPY | WM_PASTE | WM_VSCROLL | WM_ENTERSIZEMOVE
        | WM_EXITSIZEMOVE => SendMessageW(editor, message, wp, lp),
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => SendMessageW(editor, message, wp, lp),
        WM_LBUTTONDOWN | WM_LBUTTONUP | WM_MOUSEMOVE | WM_LBUTTONDBLCLK => {
            let (x, y) = mouse_position(lp);
            if sidebar::mouse(window, message, x as i32, y as i32) {
                return 0;
            }
            let mut point = POINT {
                x: x as i32,
                y: y as i32,
            };
            windows_sys::Win32::Graphics::Gdi::MapWindowPoints(window, editor, &mut point, 1);
            let local = ((point.y as u16 as usize) << 16) | point.x as u16 as usize;
            SendMessageW(editor, message, wp, local as LPARAM)
        }
        _ => DefWindowProcW(window, message, wp, lp),
    }
}
