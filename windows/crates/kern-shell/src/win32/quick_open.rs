//! Quick Open always starts beside the active document. OPENFILENAME's
//! initial directory is only a hint when the shell remembers another path.
use std::{
    ffi::OsString,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
};
use windows::{
    core::{w, HRESULT, PCWSTR},
    Win32::{
        Foundation::{ERROR_CANCELLED, HWND},
        System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_INPROC_SERVER},
        UI::Shell::{
            FileOpenDialog, IFileOpenDialog, IShellItem, SHCreateItemFromParsingName,
            FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR, FOS_PATHMUSTEXIST,
            SIGDN_FILESYSPATH,
        },
    },
};

/// Run on the frame's STA without borrowing the editor through Show.
pub(super) unsafe fn show(
    owner: windows_sys::Win32::Foundation::HWND,
    folder: Option<&Path>,
) -> Result<Option<PathBuf>, String> {
    match choose(HWND(owner), folder) {
        Ok(file) => Ok(Some(file)),
        Err(err) if err.code() == HRESULT::from_win32(ERROR_CANCELLED.0) => Ok(None),
        Err(err) => Err(format!("Quick Open failed. {err}")),
    }
}

unsafe fn choose(owner: HWND, folder: Option<&Path>) -> windows::core::Result<PathBuf> {
    let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
    dialog.SetTitle(w!("Quick Open"))?;
    dialog.SetOptions(
        dialog.GetOptions()?
            | FOS_FILEMUSTEXIST
            | FOS_PATHMUSTEXIST
            | FOS_FORCEFILESYSTEM
            | FOS_NOCHANGEDIR,
    )?;
    if let Some(folder) = folder {
        let name: Vec<_> = folder.as_os_str().encode_wide().chain([0]).collect();
        // If a document's folder was renamed or removed while it was
        // open, the system chooser can still open another file.
        let item: windows::core::Result<IShellItem> =
            SHCreateItemFromParsingName(PCWSTR(name.as_ptr()), None);
        if let Ok(item) = item {
            dialog.SetFolder(&item)?;
        }
    }
    dialog.Show(Some(owner))?;
    let name = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
    let path = OsString::from_wide(name.as_wide());
    CoTaskMemFree(Some(name.as_ptr().cast()));
    Ok(path.into())
}
