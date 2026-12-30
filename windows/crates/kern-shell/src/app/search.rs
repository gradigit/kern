//! The native window searches large revisions away from the message pump.
//! Keep only the latest request and result. Query changes reuse the same
//! in-flight Markdown projection. Edits and view switches invalidate it.
use super::*;
use kern_view::SearchSnapshot;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    mpsc, Mutex,
};

const BACKGROUND_BYTES: usize = 32 * 1024;

type Notify = Arc<dyn Fn() + Send + Sync>;

struct Request {
    number: usize,
    version: usize,
    index: SearchSnapshot,
    defer: bool,
    text: String,
}
struct Reply {
    number: usize,
    document: Arc<SearchDocument>,
    state: FindState,
}

#[derive(Default)]
struct Shared {
    pending: Mutex<Option<Request>>,
    ready: Mutex<Option<Reply>>,
    version: AtomicUsize,
    number: AtomicUsize,
    requested: AtomicUsize,
}
struct Worker {
    shared: Arc<Shared>,
    sender: mpsc::SyncSender<()>,
}

impl Worker {
    fn new(notify: Notify) -> Option<Self> {
        let state = Arc::new(Shared::default());
        let shared = Arc::clone(&state);
        let (sender, rx) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("Kern Find".into())
            .spawn(move || {
                let mut cache: Option<(usize, Arc<SearchDocument>)> = None;
                while rx.recv().is_ok() {
                    let job = state.pending.lock().unwrap().take();
                    let Some(mut job) = job else {
                        continue;
                    };
                    // Superseded automatic refreshes should never compete
                    // with a burst of edits. Explicit queries run immediately.
                    while job.defer && state.requested.load(Ordering::Acquire) != job.number {
                        match rx.recv_timeout(std::time::Duration::from_millis(16)) {
                            Ok(()) => {
                                if let Some(newer) = state.pending.lock().unwrap().take() {
                                    job = newer;
                                }
                            }
                            Err(mpsc::RecvTimeoutError::Timeout) => break,
                            Err(mpsc::RecvTimeoutError::Disconnected) => return,
                        }
                    }
                    let stale = || state.version.load(Ordering::Relaxed) != job.version;
                    if stale() {
                        continue;
                    }
                    if cache.as_ref().map(|(v, _)| *v) != Some(job.version) {
                        let previous = cache.as_ref().map(|(_, doc)| doc.as_ref());
                        let Some(document) = job.index.project_reusing(previous, stale) else {
                            continue;
                        };
                        cache = Some((job.version, Arc::new(document)));
                    }
                    let cancelled = || state.number.load(Ordering::Relaxed) != job.number;
                    if cancelled() {
                        continue;
                    }
                    let document = Arc::clone(&cache.as_ref().expect("current version").1);
                    let Some(results) = document.search_background(job.text, cancelled) else {
                        continue;
                    };
                    if cancelled() {
                        continue;
                    }
                    *state.ready.lock().unwrap() = Some(Reply {
                        number: job.number,
                        document,
                        state: results,
                    });
                    notify();
                }
            })
            .ok()?;
        Some(Self { shared, sender })
    }
    fn cancel(&self) {
        self.shared.number.fetch_add(1, Ordering::Relaxed);
        self.shared.pending.lock().unwrap().take();
        self.shared.ready.lock().unwrap().take();
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.shared.version.fetch_add(1, Ordering::Relaxed);
        self.cancel();
        // Disconnecting the sender also releases an idle worker. Its
        // receiver owns no UI objects and cancellation needs no HWND.
    }
}

#[derive(Default)]
pub(super) struct Queue {
    notify: Option<Notify>,
    worker: Option<Worker>,
}

impl Queue {
    /// Typing can be coalesced. Once the user asks to navigate or replace,
    /// wake the job immediately, even if it already took the pending slot.
    pub(super) fn expedite(&self) {
        if let Some(worker) = &self.worker {
            let number = worker.shared.number.load(Ordering::Relaxed);
            worker.shared.requested.store(number, Ordering::Release);
            let _ = worker.sender.try_send(());
        }
    }

    pub(super) fn close(&mut self) {
        self.worker.take();
    }
    pub(super) fn cancel(&self) {
        if let Some(worker) = &self.worker {
            worker.cancel();
        }
    }
    fn start(
        &mut self,
        editor: &mut EditorState<impl TextMetrics + Clone>,
        text: &str,
        stale: bool,
        refresh: bool,
    ) -> bool {
        let Some(notify) = &self.notify else {
            return false;
        };
        let size = editor.index().text_buffer().len_bytes();
        if size < BACKGROUND_BYTES {
            self.close();
            return false;
        }
        if self.worker.is_none() {
            self.worker = Worker::new(Arc::clone(notify));
        }
        let Some(worker) = &self.worker else {
            return false;
        };
        let shared = &worker.shared;
        let number = shared
            .number
            .fetch_add(1, Ordering::Relaxed)
            .wrapping_add(1);
        if stale {
            shared.version.fetch_add(1, Ordering::Relaxed);
        }
        let version = shared.version.load(Ordering::Relaxed);
        *shared.pending.lock().unwrap() = Some(Request {
            number,
            version,
            index: editor.search_snapshot(),
            defer: refresh && size >= 1024 * 1024,
            text: text.to_owned(),
        });
        shared.ready.lock().unwrap().take();
        match worker.sender.try_send(()) {
            Ok(()) | Err(mpsc::TrySendError::Full(_)) => true,
            Err(mpsc::TrySendError::Disconnected(_)) => {
                self.close();
                false
            }
        }
    }
    fn take(&self) -> Option<Reply> {
        let shared = &self.worker.as_ref()?.shared;
        let ready = shared.ready.lock().unwrap().take()?;
        (ready.number == shared.number.load(Ordering::Relaxed)).then_some(ready)
    }
}

/// Save the navigation request, not the match range. A stale revision can
/// never apply a replacement to a different result.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Target {
    From { anchor: usize, forward: bool },
    Refresh(Option<Range<usize>>),
    Inserted(Range<usize>),
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Pending {
    pub target: Target,
    pub steps: isize,
    pub replace_all: Option<bool>,
}

impl<M: TextMetrics + Clone> App<M> {
    /// Enable background document search. The callback only signals the
    /// host to deliver [`Event::FindReady`] on the owning window thread.
    pub fn with_background_find(mut self, notify: impl Fn() + Send + Sync + 'static) -> Self {
        self.search.notify = Some(Arc::new(notify));
        self
    }

    pub(super) fn queue_search(&mut self, text: &str, target: Target) -> bool {
        let Some(find) = self.find.as_mut() else {
            return false;
        };
        if !self.desktop
            || !self.search.start(
                &mut self.state,
                text,
                find.haystack_stale,
                matches!(target, Target::Refresh(_)),
            )
        {
            if find.pending.take().is_some() {
                find.haystack_stale = true;
            }
            return false;
        }
        find.haystack_stale = false;
        find.last_replacement = None;
        find.state = FindState::empty(FindQuery::document(text));
        find.pending = Some(Pending {
            target,
            steps: 0,
            replace_all: None,
        });
        find.status = Some("Searching…".into());
        true
    }

    pub(super) fn finish_search(&mut self, effects: &mut Vec<Effect>) {
        let Some(reply) = self.search.take() else {
            return;
        };
        let Some(find) = self.find.as_mut() else {
            return;
        };
        let Some(pending) = find.pending.take() else {
            return;
        };
        if find.status.as_deref() == Some("Searching…") {
            find.status = None;
        }
        find.haystack = reply.document;
        find.state = reply.state;
        let mut select = match pending.target {
            Target::From { anchor, forward } => {
                if forward {
                    find.state.next_from(anchor)
                } else {
                    find.state.prev_from(anchor)
                }
            }
            Target::Refresh(active) => {
                find.state.retain_active(active);
                None
            }
            Target::Inserted(range) => {
                find.state.next_from_avoiding(range.end, range);
                None
            }
        };
        let count = find.state.match_count();
        if pending.steps != 0 && count > 0 {
            let index =
                find.state
                    .active_index()
                    .unwrap_or(if pending.steps > 0 { count - 1 } else { 0 });
            let jump = pending.steps.rem_euclid(count as isize) as usize;
            select = find.state.set_active((index + jump) % count);
        }
        find.anchor_pending = find.state.active_index().is_none();
        if let Some(hit) = select.filter(|_| find.focused) {
            self.select_source_range(hit);
        }
        match pending.replace_all {
            Some(true) => self.replace_all(effects),
            Some(false) => self.replace_one(effects),
            None => {}
        }
        effects.push(Effect::Repaint);
    }
}
