//! Native, keyboard accessible link and image editors. See dialog 210 in kern.rc.
use super::*;
use crate::{LinkChange, LinkDraft};
use windows_sys::Win32::UI::Controls::{EM_SETLIMITTEXT, EM_SETSEL};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DialogBoxParamW, EndDialog, GetDlgItem, GetDlgItemTextW, GetWindowTextLengthW, SendMessageW,
    SetDlgItemTextW, SW_HIDE, WM_INITDIALOG,
};

const LABEL: i32 = 2101;
const TARGET: i32 = 2102;
const REMOVE: i32 = 2103;

struct Form {
    existing: bool,
    image: bool,
    label: String,
    address: String,
    change: Option<LinkChange>,
}

pub(super) unsafe fn edit(hwnd: HWND, draft: Box<LinkDraft>) {
    let mut form = Form {
        existing: draft.existing(),
        image: draft.image(),
        label: draft.label().into(),
        address: draft.address().into(),
        change: None,
    };
    if form.image && !form.existing {
        let document = with_host(hwnd, |h| h.app.path().map(Path::to_path_buf)).flatten();
        let file = match choose_image(hwnd, document.as_deref().and_then(Path::parent)) {
            Ok(Some(file)) => file,
            Ok(None) => return,
            Err(message) => return warning_box(hwnd, &message),
        };
        if form.label.is_empty() {
            form.label = file
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
        }
        form.address = image_address(document.as_deref(), &file);
    }

    // DialogBoxParamW runs synchronously, including destruction of the
    // controls. No Host or App borrow spans this nested message loop.
    let result = DialogBoxParamW(
        GetModuleHandleW(ptr::null()),
        210usize as *const u16,
        frame::owner(hwnd),
        Some(dialog_proc),
        (&mut form as *mut Form) as LPARAM,
    );
    if result == -1 {
        warning_box(hwnd, "Windows could not open the link editor.");
    } else if let Some(change) = form.change {
        dispatch(hwnd, Event::LinkEdited(draft, change));
    }
}

fn image_address(document: Option<&Path>, file: &Path) -> String {
    // The image resolver decodes percent escapes once. A literal "%20"
    // in a filename must continue to refer to those three characters.
    let absolute = document.and_then(|path| std::path::absolute(path).ok());
    absolute
        .as_deref()
        .or(document)
        .and_then(Path::parent)
        .and_then(|dir| file.strip_prefix(dir).ok())
        .unwrap_or(file)
        .to_string_lossy()
        .replace('\\', "/")
        .replace('%', "%25")
}

unsafe fn choose_image(hwnd: HWND, dir: Option<&Path>) -> Result<Option<PathBuf>, String> {
    use std::os::windows::ffi::OsStrExt;
    let mut buffer = vec![0u16; DIALOG_BUFFER];
    let filter = wide("Images\0*.png;*.jpg;*.jpeg;*.gif;*.bmp;*.tif;*.tiff\0All files\0*.*\0");
    let title = wide("Insert image");
    let initial: Option<Vec<_>> =
        dir.map(|path| path.as_os_str().encode_wide().chain([0]).collect());
    let mut dialog = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: frame::owner(hwnd),
        lpstrFilter: filter.as_ptr(),
        lpstrFile: buffer.as_mut_ptr(),
        nMaxFile: buffer.len() as u32,
        lpstrTitle: title.as_ptr(),
        lpstrInitialDir: initial.as_ref().map_or(ptr::null(), |v| v.as_ptr()),
        Flags: OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..OPENFILENAMEW::default()
    };
    if GetOpenFileNameW(&mut dialog) != 0 {
        Ok(path_from_buffer(&buffer))
    } else {
        dialog_result()
    }
}

/// Read the full contents of a Unicode dialog control. WM_SETTEXT may
/// exceed an edit's typing limit. Never turn a failed read or an isolated
/// surrogate into an edit of the underlying Markdown or preferences.
pub(super) unsafe fn field(hwnd: HWND, id: i32) -> Option<String> {
    use windows_sys::Win32::Foundation::{GetLastError, SetLastError};
    let control = GetDlgItem(hwnd, id);
    if control.is_null() {
        return None;
    }
    SetLastError(0);
    let len = GetWindowTextLengthW(control);
    if len < 0 || (len == 0 && GetLastError() != 0) {
        return None;
    }
    let capacity = len.checked_add(1)?;
    let mut buf = vec![0; capacity as usize];
    let read = GetDlgItemTextW(hwnd, id, buf.as_mut_ptr(), capacity);
    if read != len as u32 {
        return None;
    }
    String::from_utf16(&buf[..read as usize]).ok()
}

unsafe extern "system" fn dialog_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> isize {
    if msg == WM_INITDIALOG {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, lp);
        let form = lp as *const Form;
        let title = match ((*form).existing, (*form).image) {
            (false, false) => "Insert link",
            (true, false) => "Edit link",
            (false, true) => "Insert image",
            (true, true) => "Edit image",
        };
        SetWindowTextW(hwnd, wide(title).as_ptr());
        if (*form).image {
            SetDlgItemTextW(hwnd, 2111, wide("&Description").as_ptr());
            SetDlgItemTextW(hwnd, 2112, wide("&Path").as_ptr());
            SetDlgItemTextW(hwnd, REMOVE, wide("&Remove image").as_ptr());
        }
        if !(*form).existing {
            ShowWindow(GetDlgItem(hwnd, REMOVE), SW_HIDE);
        }
        for (id, text) in [(LABEL, &(*form).label), (TARGET, &(*form).address)] {
            // Zero selects the single-line EDIT maximum, as in Find.
            SendMessageW(GetDlgItem(hwnd, id), EM_SETLIMITTEXT, 0, 0);
            if SetDlgItemTextW(hwnd, id, wide(text).as_ptr()) == 0 {
                warning_box(hwnd, "Windows could not open the full link for editing.");
                EndDialog(hwnd, 2);
                return 1;
            }
        }
        let label = {
            let input = &*form;
            input.image || input.label.is_empty()
        };
        let focus = GetDlgItem(hwnd, if label { LABEL } else { TARGET });
        SetFocus(focus);
        SendMessageW(focus, EM_SETSEL, 0, -1);
        return 0;
    }
    let form = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Form;
    if form.is_null() {
        return 0;
    }
    if msg == WM_CLOSE {
        EndDialog(hwnd, 2);
        return 1;
    }
    if msg != WM_COMMAND {
        return 0;
    }
    let id = (wp & 0xffff) as i32;
    let change = match id {
        1 => {
            let (Some(label), Some(address)) = (field(hwnd, LABEL), field(hwnd, TARGET)) else {
                warning_box(hwnd, "Windows could not read the full text of the link.");
                return 1;
            };
            if address.trim().is_empty() {
                warning_box(hwnd, "Enter an address or file path.");
                SetFocus(GetDlgItem(hwnd, TARGET));
                return 1;
            }
            Some(LinkChange::Set { label, address })
        }
        REMOVE if (*form).existing => Some(LinkChange::Remove),
        2 => None,
        _ => return 0,
    };
    (*form).change = change;
    EndDialog(hwnd, id as isize);
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_local_images_follow_the_document_and_keep_percent_signs() {
        let doc = Path::new(r"C:\project\doc.md");
        let file = Path::new(r"C:\project\assets\꽃 100%20.png");
        let address = image_address(Some(doc), file);
        assert_eq!(address, "assets/꽃 100%2520.png");
        assert_eq!(
            crate::image::resolve_image_path(doc.parent(), &address).unwrap(),
            file
        );
        assert_eq!(
            image_address(None, file),
            "C:/project/assets/꽃 100%2520.png"
        );
        let outside = image_address(Some(doc), Path::new(r"D:\art.png"));
        assert_eq!(outside, "D:/art.png");
        assert!(crate::image::resolve_image_path(doc.parent(), &outside).is_err());
        let here = std::env::current_dir().unwrap();
        let chosen = here.join("images").join("a.png");
        for relative in ["doc.md", r".\doc.md", r"sub\..\doc.md"] {
            assert_eq!(
                image_address(Some(Path::new(relative)), &chosen),
                "images/a.png"
            );
        }
    }
}
