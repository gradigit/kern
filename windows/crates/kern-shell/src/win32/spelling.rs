//! One lazy COM worker shared by the editor windows. A new viewport or
//! document retires the old ticket, even during an in-flight provider call.
//! The notification is only a wake-up: it owns no pointer or result data.
use super::{App, PlatformMetrics};
use crate::app::spelling::{Issue, Key, Request};
use std::{
    cell::RefCell,
    rc::{Rc, Weak as Client},
    sync::{mpsc, Arc, OnceLock, Weak},
};
use windows_sys::Win32::{
    Foundation::HWND,
    UI::{
        Input::KeyboardAndMouse::GetKeyboardLayout,
        WindowsAndMessaging::{KillTimer, PostMessageW, SetTimer, WM_APP},
    },
};

mod provider;
pub(super) const READY: u32 = WM_APP + 49;
pub(super) const TIMER: usize = 0x5350;
const PAUSE_MS: u32 = 260;
type Reply = OnceLock<Vec<Issue>>;
pub(super) type MenuReply = OnceLock<Arc<[String]>>;
pub(super) const MENU_READY: u32 = WM_APP + 50;

struct Job {
    hwnd: usize,
    work: Work,
}

enum Work {
    Check {
        language: u16,
        request: Request,
        answer: Weak<Reply>,
    },
    Suggest {
        dictionary: Arc<str>,
        word: String,
        answer: Weak<MenuReply>,
    },
}

impl Work {
    fn run(self, provider: Option<&mut provider::Provider>) -> Option<u32> {
        match self {
            Self::Check {
                language,
                request,
                answer,
            } => {
                let current = || answer.strong_count() != 0;
                if !current() {
                    return None;
                }
                let issues =
                    provider.map_or_else(Vec::new, |c| c.check(language, &request, current));
                let _ = answer.upgrade()?.set(issues);
                Some(READY)
            }
            Self::Suggest {
                dictionary,
                word,
                answer,
            } => {
                if answer.strong_count() == 0 {
                    return None;
                }
                let choices = provider.map_or_else(Arc::default, |c| c.suggest(&dictionary, &word));
                let _ = answer.upgrade()?.set(choices);
                Some(MENU_READY)
            }
        }
    }
}

thread_local! {
    static WORKER: RefCell<Client<mpsc::Sender<Job>>> = const { RefCell::new(Client::new()) };
}

fn worker() -> Option<Rc<mpsc::Sender<Job>>> {
    WORKER.with(|slot| {
        if let Some(existing) = slot.borrow().upgrade() {
            return Some(existing);
        }
        let (sender, queue) = mpsc::channel::<Job>();
        std::thread::Builder::new()
            .name("Kern spelling".into())
            .spawn(move || {
                let mut checker = provider::Provider::new();
                for job in queue {
                    if let Some(message) = job.work.run(checker.as_mut()) {
                        // SAFETY: no window data is accessed by the worker.
                        // A late notification can at most request a repaint.
                        unsafe {
                            PostMessageW(job.hwnd as HWND, message, 0, 0);
                        }
                    }
                }
            })
            .ok()?;
        let shared = Rc::new(sender);
        *slot.borrow_mut() = Rc::downgrade(&shared);
        Some(shared)
    })
}

#[derive(Default)]
pub(super) struct Session {
    sender: Option<Rc<mpsc::Sender<Job>>>,
    pending: bool,
    language: u16,
    key: Option<Key>,
    reply: Option<Arc<Reply>>,
    painted: Vec<Issue>,
}

fn input_language() -> u16 {
    // SAFETY: zero asks for the calling thread's active keyboard layout.
    unsafe { GetKeyboardLayout(0) as usize as u16 }
}

impl Session {
    pub(super) fn issues(&self) -> &[Issue] {
        &self.painted
    }

    pub(super) fn at(
        &self,
        app: &App<PlatformMetrics>,
        mouse: Option<(f32, f32)>,
    ) -> Option<&Issue> {
        if self.key.is_none() || self.key != app.spelling_key() || self.language != input_language()
        {
            return None;
        }
        app.spelling_target(self.issues(), mouse)
    }

    pub(super) fn suggest(&self, hwnd: HWND, issue: &Issue) -> Option<Arc<MenuReply>> {
        let answer = Arc::new(OnceLock::new());
        let work = Work::Suggest {
            dictionary: issue.dictionary.clone()?,
            word: issue.word.clone(),
            answer: Arc::downgrade(&answer),
        };
        self.sender
            .as_ref()?
            .send(Job {
                hwnd: hwnd as usize,
                work,
            })
            .ok()?;
        Some(answer)
    }

    pub(super) fn refresh(&mut self, hwnd: HWND, app: &App<PlatformMetrics>) {
        if !app.config().spellcheck {
            self.sender = None;
        }
        let key = app.spelling_key();
        let language = if key.is_some() { input_language() } else { 0 };
        if key == self.key && self.language == language {
            if self.reply.as_ref().is_some_and(|r| r.get().is_some()) {
                let reply = self.reply.take().unwrap();
                self.painted = Arc::unwrap_or_clone(reply).into_inner().unwrap();
            }
            return;
        }
        self.reply = None;
        match (&self.key, &key) {
            (Some(old), Some(new)) if self.language == language && !self.painted.is_empty() => {
                app.retain_spelling(old, new, &mut self.painted)
            }
            _ => self.painted.clear(),
        }
        self.key = key;
        self.language = language;
        // SAFETY: this window owns the timer. It dispatches to the window
        // procedure without a callback and resets on subsequent changes.
        unsafe {
            if self.key.is_some() {
                self.pending = SetTimer(hwnd, TIMER, PAUSE_MS, None) != 0;
            } else {
                if self.pending {
                    KillTimer(hwnd, TIMER);
                }
                self.pending = false;
            }
        }
    }

    pub(super) fn submit(&mut self, hwnd: HWND, app: &App<PlatformMetrics>) {
        // SAFETY: the timer belongs to this live window.
        unsafe {
            KillTimer(hwnd, TIMER);
        }
        if !std::mem::take(&mut self.pending) {
            return;
        }
        let Some(request) = app.spelling_request() else {
            self.reply = None;
            return;
        };
        if self.key.as_ref() != Some(&request.key) || self.language != input_language() {
            self.refresh(hwnd, app);
            return;
        }
        let answer = Arc::new(OnceLock::new());
        if self.sender.is_none() {
            self.sender = worker();
        }
        if let Some(sender) = &self.sender {
            let job = Job {
                hwnd: hwnd as usize,
                work: Work::Check {
                    language: self.language,
                    request,
                    answer: Arc::downgrade(&answer),
                },
            };
            if sender.send(job).is_ok() {
                self.reply = Some(answer);
            } else {
                self.sender = None;
            }
        }
    }
}
