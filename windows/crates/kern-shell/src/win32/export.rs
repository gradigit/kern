//! Background export requests belong to the process, not the source tab.
//! On exit the last window waits for accepted writes to finish.
use super::*;
use crate::ExportStyle;
use std::{cell::RefCell, thread::JoinHandle};
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub(super) const READY: u32 = WM_APP + 40;
const STYLES: [ExportStyle; 4] = [
    ExportStyle::Gfm,
    ExportStyle::Portable,
    ExportStyle::Lint,
    ExportStyle::Kern,
];

struct Pending {
    path: PathBuf,
    worker: JoinHandle<std::io::Result<()>>,
}

thread_local! {
    static WRITES: RefCell<Vec<Pending>> = const {RefCell::new(Vec::new())};
}

pub(super) fn busy(path: &Path) -> bool {
    let key = crate::recent_key(&path.to_string_lossy());
    WRITES.with_borrow(|writes| {
        writes
            .iter()
            .any(|w| crate::recent_key(&w.path.to_string_lossy()) == key)
    })
}

pub(super) unsafe fn start(hwnd: HWND) {
    let Some(mut request) = with_host(hwnd, |h| h.app.markdown_export()) else {
        return;
    };
    let selected = STYLES
        .iter()
        .position(|style| *style == request.style())
        .unwrap_or_default() as u32
        + 1;
    let filter = wide(concat!(
        "GFM with Kern extensions (*.md)\0*.md\0",
        "Portable GFM with Unicode checkboxes (*.md)\0*.md\0",
        "Lint GFM with bullet tasks (*.md)\0*.md\0",
        "Kern Markdown (*.md)\0*.md\0",
    ));
    let (path, choice) = match write_dialog(
        hwnd,
        Some(&request.suggested_path()),
        "Export Markdown",
        filter,
        selected,
    ) {
        Ok(Some(value)) => value,
        Ok(None) => return,
        Err(message) => return message_box(hwnd, &message),
    };
    if let Some(style) = STYLES.get(choice.saturating_sub(1) as usize) {
        request.set_style(*style);
    }
    if busy(&path) {
        return warning_box(hwnd, "Kern is already exporting a copy to this file.");
    }
    let open = frame::open_paths();
    let destination = path.clone();
    let signal = hwnd as usize;
    let work = std::thread::Builder::new()
        .name("kern-export".into())
        .spawn(move || {
            let result = request.write(&destination, &open);
            // No pointers cross the thread boundary. The file timer also
            // collects results in case the source tab has since been closed.
            PostMessageW(signal as HWND, READY, 0, 0);
            result
        });
    match work {
        Ok(worker) => WRITES.with_borrow_mut(|jobs| jobs.push(Pending { path, worker })),
        Err(err) => message_box(hwnd, &format!("Could not start the export.\n\n{err}")),
    }
}

pub(super) unsafe fn collect(hwnd: HWND, at_exit: bool) {
    // Drop the borrow before displaying an error in a nested message loop.
    while let Some(job) = WRITES.with_borrow_mut(|jobs| {
        let i = jobs
            .iter()
            .position(|j| at_exit || j.worker.is_finished())?;
        Some(jobs.swap_remove(i))
    }) {
        let result = job
            .worker
            .join()
            .unwrap_or_else(|_| Err(std::io::Error::other("The export worker stopped.")));
        if let Err(err) = result {
            message_box(
                hwnd,
                &format!("Could not export {}.\n\n{err}", job.path.display()),
            );
        }
    }
}
