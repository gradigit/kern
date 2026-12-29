//! Opening Kern from Explorer or the Start menu while the tray is active
//! should reuse that application. Only send absolute names. The receiver
//! takes an owned copy before returning to the caller.
use super::*;
use std::collections::VecDeque;
use std::ffi::OsString;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0},
    System::{
        DataExchange::COPYDATASTRUCT,
        Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject},
    },
};

const TAG: usize = 0x4b524e31;
pub(super) const OPEN_PATHS: u32 = WM_APP + 48;
thread_local! {
    static PENDING:RefCell<VecDeque<Vec<PathBuf>>>=const{RefCell::new(VecDeque::new())};
}

pub(super) fn name() -> String {
    let mut hash = DefaultHasher::new();
    if let Some(path) = config_path() {
        crate::config::recent_key(&path.to_string_lossy()).hash(&mut hash);
    }
    format!("Kern.Background.{:016x}", hash.finish())
}

// Serialize just the discovery and creation of the broker window.
// Drop the handle before pumping any file dialogs.
pub(super) struct Claim(HANDLE);

impl Claim {
    pub(super) unsafe fn acquire() -> io::Result<Self> {
        let key = wide(&format!("Local\\{}", name()));
        let handle = CreateMutexW(ptr::null(), 0, key.as_ptr());
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        if !matches!(
            WaitForSingleObject(handle, 5000),
            WAIT_OBJECT_0 | WAIT_ABANDONED
        ) {
            CloseHandle(handle);
            return Err(io::Error::other("Another Kern launch is still starting."));
        }
        Ok(Self(handle))
    }
}
impl Drop for Claim {
    fn drop(&mut self) {
        unsafe {
            ReleaseMutex(self.0);
            CloseHandle(self.0);
        }
    }
}

pub(super) unsafe fn existing() -> HWND {
    FindWindowW(wide(CLASS).as_ptr(), wide(&name()).as_ptr())
}

pub(super) unsafe fn send(window: HWND, paths: &[PathBuf]) -> bool {
    let mut data = Vec::<u16>::new();
    for path in paths {
        let path = normalized(path);
        if !path.is_absolute() {
            return false;
        }
        data.extend(path.as_os_str().encode_wide());
        data.push(0);
    }
    data.push(0);
    let Ok(bytes) = u32::try_from(data.len() * 2) else {
        return false;
    };
    let payload = COPYDATASTRUCT {
        dwData: TAG,
        cbData: bytes,
        lpData: data.as_mut_ptr().cast(),
    };
    let mut pid = 0;
    GetWindowThreadProcessId(window, &mut pid);
    if pid != 0 {
        AllowSetForegroundWindow(pid);
    }
    let mut reply = 0;
    SendMessageTimeoutW(
        window,
        WM_COPYDATA,
        0,
        &payload as *const _ as LPARAM,
        SMTO_ABORTIFHUNG | SMTO_BLOCK,
        5000,
        &mut reply,
    ) != 0
        && reply == 1
}

fn decode(units: &[u16]) -> Option<Vec<PathBuf>> {
    let mut data = units.strip_suffix(&[0])?;
    let mut paths = Vec::new();
    while !data.is_empty() {
        let end = data.iter().position(|c| *c == 0)?;
        let path = PathBuf::from(OsString::from_wide(&data[..end]));
        if !path.is_absolute() {
            return None;
        }
        paths.push(path);
        data = &data[end + 1..];
    }
    Some(paths)
}

pub(super) unsafe fn receive(window: HWND, lp: LPARAM) -> LRESULT {
    // Windows delivers the marshalled buffer only for this WM_COPYDATA
    // call. 32,767 UTF-16 units is the Windows command line limit, and
    // resolving many relative names can expand that payload.
    let Some(data) = (lp as *const COPYDATASTRUCT).as_ref() else {
        return 0;
    };
    if data.dwData != TAG
        || data.cbData == 0
        || data.cbData > 16 * 1024 * 1024
        || data.cbData % 2 != 0
        || data.lpData.is_null()
    {
        return 0;
    }
    let mut units = vec![0u16; data.cbData as usize / 2];
    ptr::copy_nonoverlapping(
        data.lpData.cast::<u8>(),
        units.as_mut_ptr().cast(),
        data.cbData as usize,
    );
    let Some(paths) = decode(&units) else {
        return 0;
    };
    if PostMessageW(window, OPEN_PATHS, 0, 0) == 0 {
        return 0;
    }
    PENDING.with(|q| q.borrow_mut().push_back(paths));
    1
}

pub(super) fn next() -> Option<Vec<PathBuf>> {
    PENDING.with(|q| q.borrow_mut().pop_front())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn forward_absolute_unicode_paths_and_reject_incomplete_or_relative_names() {
        let a = r"C:\documents\한글 📝.md";
        let b = r"\\server\share\one.md";
        let units: Vec<u16> = format!("{a}\0{b}\0\0").encode_utf16().collect();
        assert_eq!(decode(&units), Some(vec![a.into(), b.into()]));
        assert!(decode(&units[..units.len() - 1]).is_none());
        assert_eq!(decode(&[0]), Some(vec![]));
        assert!(decode(&wide("relative.md\0")).is_none());
    }
}
