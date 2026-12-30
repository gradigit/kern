//! This executable has one test. Bind only its own process and worker
//! thread to a new noninteractive window station for their whole lifetime.
//! Another desktop on WinSta0 would still use the user's clipboard.
use std::{
    env,
    ffi::OsStr,
    fs, io,
    mem::size_of,
    os::windows::ffi::OsStrExt,
    path::PathBuf,
    ptr, thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows_sys::{
    w,
    Win32::{
        Foundation::{CloseHandle, GENERIC_ALL, HANDLE, HWND, WAIT_OBJECT_0, WAIT_TIMEOUT},
        System::{StationsAndDesktops::*, Threading::*},
        UI::WindowsAndMessaging::*,
    },
};

fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain([0]).collect()
}

#[track_caller]
pub fn check(ok: bool) {
    assert!(ok, "Windows error: {}", io::Error::last_os_error());
}

fn name(object: HANDLE) -> Vec<u16> {
    let mut data = [0u16; 128];
    let mut n = 0;
    // SAFETY: UOI_NAME returns a NUL-terminated UTF-16 string in this buffer.
    check(
        unsafe {
            GetUserObjectInformationW(
                object,
                UOI_NAME,
                data.as_mut_ptr().cast(),
                size_of_val(&data) as u32,
                &mut n,
            )
        } != 0,
    );
    data[..n as usize / 2].to_vec()
}

pub struct Station {
    id: String,
    dir: PathBuf,
    pub owner: HWND,
}

impl Station {
    pub fn new() -> Self {
        let id = format!(
            "KernClipboard{}x{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        // SAFETY: non-inheritable, process-local handles, no existing station
        // can be reused. Do not touch a clipboard until both bindings pass.
        unsafe {
            let station = CreateWindowStationW(
                wide(&id).as_ptr(),
                CWF_CREATE_ONLY,
                WINSTA_ALL_ACCESS as u32,
                ptr::null(),
            );
            check(!station.is_null());
            check(SetProcessWindowStation(station) != 0);
            let desk = CreateDesktopW(
                w!("Test"),
                ptr::null(),
                ptr::null(),
                0,
                GENERIC_ALL,
                ptr::null(),
            );
            check(!desk.is_null());
            check(SetThreadDesktop(desk) != 0);
        }
        let dir = env::temp_dir().join(&id);
        fs::create_dir(&dir).unwrap();
        let mut station = Self {
            id,
            dir,
            owner: ptr::null_mut(),
        };
        station.verify();
        // SAFETY: a message-only static control on this desktop serves as
        // the owner for our test data. Never open the clipboard with NULL.
        station.owner = unsafe {
            CreateWindowExW(
                0,
                w!("STATIC"),
                ptr::null(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
            )
        };
        check(!station.owner.is_null());
        station
    }

    pub fn verify(&self) {
        // SAFETY: both handles are obtained from the calling process/thread.
        unsafe {
            let current = GetProcessWindowStation();
            assert_eq!(name(current), wide(&self.id));
            let mut flags = USEROBJECTFLAGS::default();
            check(
                GetUserObjectInformationW(
                    current,
                    UOI_FLAGS,
                    (&raw mut flags).cast(),
                    size_of_val(&flags) as u32,
                    ptr::null_mut(),
                ) != 0,
            );
            assert_eq!(flags.dwFlags & WSF_VISIBLE as u32, 0);
            assert_eq!(name(GetThreadDesktop(GetCurrentThreadId())), wide("Test"));
        }
    }

    pub fn launch(&self, file: &str, text: &str) -> Editor {
        self.verify();
        let path = self.dir.join(file);
        fs::write(&path, text).unwrap();
        let exe = wide(env!("CARGO_BIN_EXE_kern-shell"));
        let mut command = wide(format!("kern-shell.exe {file}"));
        let mut station = wide(format!(r"{}\Test", self.id));
        let startup = STARTUPINFOW {
            cb: size_of::<STARTUPINFOW>() as u32,
            lpDesktop: station.as_mut_ptr(),
            ..Default::default()
        };
        let mut process = PROCESS_INFORMATION::default();
        let mut environment = Vec::new();
        for key in [
            "APPDATA",
            "KERN_TEXT_BACKEND",
            "LOCALAPPDATA",
            "SystemRoot",
            "TEMP",
            "TMP",
            "WINDIR",
        ] {
            let mut field = std::ffi::OsString::from(format!("{key}="));
            if matches!(key, "SystemRoot" | "WINDIR" | "KERN_TEXT_BACKEND") {
                let Some(value) = env::var_os(key) else {
                    continue;
                };
                field.push(value);
            } else {
                field.push(&self.dir);
            }
            environment.extend(wide(field));
        }
        environment.push(0);
        // SAFETY: all strings live through CreateProcess. No inherited
        // handles can override the explicit station and desktop.
        unsafe {
            check(
                CreateProcessW(
                    exe.as_ptr(),
                    command.as_mut_ptr(),
                    ptr::null(),
                    ptr::null(),
                    0,
                    CREATE_UNICODE_ENVIRONMENT | CREATE_NO_WINDOW,
                    environment.as_ptr().cast(),
                    wide(&self.dir).as_ptr(),
                    &startup,
                    &mut process,
                ) != 0,
            );
            CloseHandle(process.hThread);
        }
        let mut app = Editor {
            process: process.hProcess,
            window: ptr::null_mut(),
            path,
        };
        let deadline = Instant::now() + Duration::from_secs(25);
        while Instant::now() < deadline {
            // SAFETY: only windows on our private desktop are discoverable.
            unsafe {
                let mut window = ptr::null_mut();
                loop {
                    window =
                        FindWindowExW(ptr::null_mut(), window, w!("KernShellWindow"), ptr::null());
                    if window.is_null() {
                        break;
                    }
                    let mut pid = 0;
                    GetWindowThreadProcessId(window, &mut pid);
                    if pid == process.dwProcessId && IsWindowVisible(window) != 0 {
                        app.window = window;
                        app.send(WM_NULL, 0);
                        if !app.editor().is_null() {
                            return app;
                        }
                    }
                }
                if WaitForSingleObject(app.process, 0) != WAIT_TIMEOUT {
                    let mut code = 0;
                    GetExitCodeProcess(app.process, &mut code);
                    panic!("Kern exited with {code:#x} before showing the editor");
                }
            }
            thread::sleep(Duration::from_millis(20));
        }
        panic!("no Kern window on the test desktop")
    }
}

impl Drop for Station {
    fn drop(&mut self) {
        // SAFETY: local window, destroyed on its creating thread.
        unsafe {
            DestroyWindow(self.owner);
        }
        let _ = fs::remove_dir_all(&self.dir);
        // The station and thread desktop stay bound up to process exit.
        // Windows releases their handles when this one-test binary exits.
    }
}

pub struct Editor {
    process: HANDLE,
    window: HWND,
    pub path: PathBuf,
}

#[track_caller]
pub fn send(window: HWND, message: u32, wp: usize) {
    assert!(!window.is_null());
    let mut r = 0;
    // SAFETY: test-owned window, scalar message parameters, bounded wait.
    check(
        unsafe { SendMessageTimeoutW(window, message, wp, 0, SMTO_ABORTIFHUNG, 15000, &mut r) }
            != 0,
    );
}

impl Editor {
    pub fn editor(&self) -> HWND {
        // SAFETY: this frame belongs to the launched Kern process.
        unsafe {
            FindWindowExW(
                self.window,
                ptr::null_mut(),
                w!("KernDocumentWindow"),
                ptr::null(),
            )
        }
    }

    pub fn send(&self, message: u32, wp: usize) {
        send(self.window, message, wp)
    }

    pub fn menu(&self, id: usize) {
        self.send(WM_COMMAND, id);
    }

    pub fn close(self) {
        // SAFETY: only request normal exit of the launched editor.
        unsafe {
            check(PostMessageW(self.window, WM_CLOSE, 0, 0) != 0);
            assert_eq!(WaitForSingleObject(self.process, 15000), WAIT_OBJECT_0);
            let mut code = 0;
            check(GetExitCodeProcess(self.process, &mut code) != 0);
            assert_eq!(code, 0);
        }
    }
}

impl Drop for Editor {
    fn drop(&mut self) {
        // SAFETY: this handle came from our successful CreateProcessW.
        // A failed assertion must never leave an invisible child behind.
        unsafe {
            if WaitForSingleObject(self.process, 0) == WAIT_TIMEOUT {
                TerminateProcess(self.process, 1);
                WaitForSingleObject(self.process, 15000);
            }
            CloseHandle(self.process);
        }
    }
}
