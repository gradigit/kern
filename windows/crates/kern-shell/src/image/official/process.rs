//! Windows launches a configured program directly. Keep the renderer and
//! its browser children in a per-render job so cancellation closes both.
use super::Renderer;
use std::ffi::OsString;
use std::os::windows::{
    ffi::OsStringExt,
    io::{AsRawHandle, FromRawHandle, OwnedHandle},
    process::CommandExt,
};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use windows_sys::Win32::{
    Foundation::LocalFree,
    System::{
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
            SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        },
        Threading::CREATE_NO_WINDOW,
    },
    UI::Shell::CommandLineToArgvW,
};

fn job() -> Option<OwnedHandle> {
    // SAFETY: Unnamed, non-inheritable job. The local handle is the only owner.
    unsafe {
        let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if handle.is_null() {
            return None;
        }
        let owner = OwnedHandle::from_raw_handle(handle);
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        (SetInformationJobObject(
            handle,
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            std::mem::size_of_val(&limits) as u32,
        ) != 0)
            .then_some(owner)
    }
}

fn command_line(raw: &str) -> Option<Vec<OsString>> {
    if raw.trim().is_empty() || raw.contains('\0') {
        return None;
    }
    let line: Vec<_> = raw.trim().encode_utf16().chain([0]).collect();
    let mut count = 0;
    // SAFETY: NUL-terminated input. The OS returns count NUL-terminated
    // strings in one allocation. Copy them before releasing that allocation.
    unsafe {
        let args = CommandLineToArgvW(line.as_ptr(), &mut count);
        if args.is_null() {
            return None;
        }
        let parts = std::slice::from_raw_parts(args, count as usize)
            .iter()
            .map(|&p| {
                let mut len = 0;
                while *p.add(len) != 0 {
                    len += 1;
                }
                OsString::from_wide(std::slice::from_raw_parts(p, len))
            })
            .collect::<Vec<_>>();
        LocalFree(args.cast());
        Some(parts)
    }
}

// On Windows node distributions commonly ship npx.cmd and mmdc.cmd
// alongside their JavaScript. Preserve PATH order, including native .exe.
fn program(path: &Path) -> Option<PathBuf> {
    if path.components().count() > 1 {
        return std::path::absolute(path).ok();
    }
    for dir in std::env::split_paths(&std::env::var_os("PATH")?) {
        let candidate = dir.join(path);
        if candidate.extension().is_some() {
            if candidate.is_file() {
                return std::path::absolute(candidate).ok();
            }
        } else {
            for ext in ["exe", "cmd", "bat"] {
                let program = candidate.with_extension(ext);
                if program.is_file() {
                    return std::path::absolute(program).ok();
                }
            }
        }
    }
    None
}

pub(super) fn run(renderer: &Renderer, work: &Path, active: &dyn Fn() -> bool) -> bool {
    let Some(args) = command_line(&renderer.command) else {
        return false;
    };
    let Some(exe) = args.first().and_then(|name| program(Path::new(name))) else {
        return false;
    };
    let mut cmd = Command::new(exe);
    cmd.args(&args[1..])
        .arg("-i")
        .arg(work.join("diagram.mmd"))
        .arg("-o")
        .arg(work.join("diagram.png"))
        .args([
            "-b",
            "transparent",
            "-w",
            &renderer.width.to_string(),
            "-t",
            renderer.theme(),
            "-q",
        ])
        .current_dir(work)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if !renderer.puppeteer.is_empty() {
        cmd.args(["-p", &renderer.puppeteer]);
    }
    execute(&mut cmd, renderer.timeout, active)
}

fn execute(cmd: &mut Command, timeout: Duration, active: &dyn Fn() -> bool) -> bool {
    let Some(owner) = job() else {
        return false;
    };
    if !active() {
        return false;
    }
    let Ok(mut child) = cmd.spawn() else {
        return false;
    };
    // SAFETY: Both handles remain open throughout assignment.
    if unsafe { AssignProcessToJobObject(owner.as_raw_handle(), child.as_raw_handle()) } == 0 {
        let _ = child.kill();
        let _ = child.wait();
        return false;
    }
    let started = Instant::now();
    while active() && started.elapsed() < timeout {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) => std::thread::sleep(Duration::from_millis(40)),
            Err(_) => break,
        }
    }
    drop(owner);
    let _ = child.wait();
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeouts_and_tab_closure_reap_a_running_child() {
        // Start this test binary with only the ignored sleeping fixture.
        // No shell, live renderer, network access or browser needed.
        for close in [true, false] {
            let start = Instant::now();
            let mut command = Command::new(std::env::current_exe().unwrap());
            command
                .args([
                    "--ignored",
                    "--exact",
                    "image::official::process::tests::sleeping_renderer_fixture",
                ])
                .env("KERN_SLEEP_FIXTURE", "1")
                .creation_flags(CREATE_NO_WINDOW)
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            assert!(!execute(
                &mut command,
                Duration::from_millis(500),
                &|| !close || start.elapsed() < Duration::from_millis(80)
            ));
            let elapsed = start.elapsed();
            assert!(elapsed < Duration::from_secs(3));
            if !close {
                assert!(elapsed >= Duration::from_millis(500));
            }
        }
    }

    #[test]
    #[ignore = "spawned inside the renderer process lifetime test"]
    fn sleeping_renderer_fixture() {
        if std::env::var_os("KERN_SLEEP_FIXTURE").is_some() {
            std::thread::sleep(Duration::from_secs(8));
        }
    }

    #[test]
    fn command_keeps_windows_separators_and_quoted_unicode_arguments() {
        let parts = command_line(r#""C:\Program Files\cli.exe" -x "D:\한 글\file.json""#).unwrap();
        assert_eq!(
            parts,
            [r"C:\Program Files\cli.exe", "-x", r"D:\한 글\file.json"]
        );
        assert_eq!(
            command_line("npx -y package").unwrap(),
            ["npx", "-y", "package"]
        );
        assert!(command_line("   ").is_none());
    }
}
