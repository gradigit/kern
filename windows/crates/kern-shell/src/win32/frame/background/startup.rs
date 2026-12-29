//! The per-user Startup entry is a normal shell link. Tests and portable
//! profiles can redirect APPDATA without touching the logged-in profile.
use std::{
    ffi::{OsStr, OsString},
    fs, io,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    ptr,
};
use windows::{
    core::{Interface, PCWSTR},
    Win32::{
        System::Com::{
            CoCreateInstance, CoTaskMemFree, IPersistFile, CLSCTX_INPROC_SERVER, STGM_READ,
        },
        UI::Shell::{
            FOLDERID_RoamingAppData, FOLDERID_Startup, IShellLinkW, SHGetKnownFolderPath,
            ShellLink, KF_FLAG_DEFAULT, SLGP_RAWPATH,
        },
    },
};

pub(super) const ARG: &str = "--background";
const FILE: &str = "Kern (background).lnk";

fn wide(value: &OsStr) -> Vec<u16> {
    value.encode_wide().chain(Some(0)).collect()
}
fn path_eq(a: &Path, b: &Path) -> bool {
    a == b
        || crate::config::recent_key(&a.to_string_lossy())
            == crate::config::recent_key(&b.to_string_lossy())
}

unsafe fn known_folder(folder: &windows::core::GUID) -> io::Result<PathBuf> {
    let text = SHGetKnownFolderPath(folder, KF_FLAG_DEFAULT, None)?;
    let path = OsString::from_wide(text.as_wide());
    CoTaskMemFree(Some(text.as_ptr().cast()));
    Ok(path.into())
}

unsafe fn location() -> io::Result<PathBuf> {
    let root = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(|| io::Error::other("No roaming application data folder."))?;
    let roaming = known_folder(&FOLDERID_RoamingAppData)?;
    let directory = if path_eq(&root, &roaming) {
        known_folder(&FOLDERID_Startup)?
    } else {
        root.join(r"Microsoft\Windows\Start Menu\Programs\Startup")
    };
    Ok(directory.join(FILE))
}

fn from_buffer(units: &[u16]) -> OsString {
    let len = units.iter().position(|u| *u == 0).unwrap_or(units.len());
    OsString::from_wide(&units[..len])
}

/// Return whether an operation changed the link. Never replace a different
/// installation's registration or delete an unrelated shortcut.
unsafe fn update(path: &Path, exe: &Path, enabled: bool) -> io::Result<bool> {
    let present = path.try_exists()?;
    if !enabled && !present {
        return Ok(false);
    }
    let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
    let file: IPersistFile = shell.cast()?;
    let name = wide(path.as_os_str());
    if present {
        file.Load(PCWSTR(name.as_ptr()), STGM_READ)?;
        let mut target = vec![0u16; 32768];
        let mut arguments = [0u16; 256];
        shell.GetPath(&mut target, ptr::null_mut(), SLGP_RAWPATH.0 as u32)?;
        shell.GetArguments(&mut arguments)?;
        let owner = PathBuf::from(from_buffer(&target));
        if !path_eq(&owner, exe) || from_buffer(&arguments) != ARG {
            if !enabled {
                return Ok(false);
            }
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "A different shortcut already occupies Kern's Startup location.",
            ));
        }
        if enabled {
            return Ok(false);
        }
        drop(file);
        drop(shell);
        fs::remove_file(path)?;
    } else {
        let parent = path
            .parent()
            .ok_or_else(|| io::Error::other("Startup folder is missing."))?;
        fs::create_dir_all(parent)?;
        let target = wide(exe.as_os_str());
        shell.SetPath(PCWSTR(target.as_ptr()))?;
        shell.SetArguments(windows::core::w!("--background"))?;
        shell.SetDescription(windows::core::w!(
            "Keep Kern available in the notification area"
        ))?;
        if let Some(base) = exe.parent() {
            let directory = wide(base.as_os_str());
            shell.SetWorkingDirectory(PCWSTR(directory.as_ptr()))?;
        }
        file.Save(PCWSTR(name.as_ptr()), true)?;
    }
    Ok(true)
}

pub(super) unsafe fn set(enabled: bool) -> io::Result<bool> {
    update(&location()?, &std::env::current_exe()?, enabled)
}
