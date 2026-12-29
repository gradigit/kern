//! Image IO, version checks and decoding never hold an editor or a window
//! reference. Each document owns a receiver. Resetting it before a directory
//! change or a permission change makes every earlier result ineligible.

use super::*;
use std::collections::HashSet;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

type Wake = Arc<dyn Fn() + Send + Sync>;

// Bound both request metadata and completed pixels awaiting a paint.
const PENDING: usize = 48;
const RECHECK: Duration = Duration::from_millis(900);

pub(super) struct Queue {
    wake: Wake,
    session: Arc<()>,
    pending: HashSet<String>,
    pub(super) checked: HashMap<String, (Option<CacheKey>, Instant)>,
    send: mpsc::SyncSender<Reply>,
    receive: mpsc::Receiver<Reply>,
    deferred: bool,
}

impl Queue {
    fn new(wake: Wake) -> Self {
        let (send, receive) = mpsc::sync_channel(2);
        Self {
            wake,
            session: Arc::new(()),
            pending: HashSet::new(),
            checked: HashMap::new(),
            send,
            receive,
            deferred: false,
        }
    }
}

struct Job {
    target: Target,
    name: String,
    local: Option<PathBuf>,
    previous: Option<Option<CacheKey>>,
    active: std::sync::Weak<()>,
    send: mpsc::SyncSender<Reply>,
    wake: Wake,
}

enum Change {
    Same,
    Loaded(Option<DecodedImage>),
}

struct Reply {
    name: String,
    version: Option<CacheKey>,
    change: Change,
}

impl Job {
    fn run(self) {
        let active = || self.active.strong_count() != 0;
        if !active() {
            return;
        }
        let (version, change) = if let Some(path) = self.local {
            let key = cache_key(&path).ok();
            let change = if self.previous.as_ref() == Some(&key) {
                Change::Same
            } else {
                Change::Loaded(
                    key.as_ref()
                        .and_then(|_| decode_file(&path, self.target).ok()),
                )
            };
            (key, change)
        } else {
            #[cfg(windows)]
            let pixels = http::fetch(self.name.trim(), active)
                .and_then(|bytes| decode_bytes(Path::new(&self.name), &bytes, self.target).ok());
            #[cfg(not(windows))]
            let pixels = None;
            (None, Change::Loaded(pixels))
        };
        let reply = Reply {
            name: self.name,
            version,
            change,
        };
        if active() && self.send.send(reply).is_ok() {
            (self.wake)();
        }
    }
}

// The UI thread owns the senders. Its exit closes the queues. Local disks
// never wait for a web timeout. All tabs share these workers.
thread_local! {
    static FILES: mpsc::Sender<Job> = workers("kern-image", 1);
    static WEB: mpsc::Sender<Job> = workers("kern-web-image", 2);
}

fn workers(name: &str, count: usize) -> mpsc::Sender<Job> {
    let (send, receive) = mpsc::channel::<Job>();
    let receive = Arc::new(Mutex::new(receive));
    for _ in 0..count {
        let receive = Arc::clone(&receive);
        let _ = std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || loop {
                let job = receive.lock().expect("image queue").recv();
                let Ok(job) = job else { return };
                job.run();
            });
    }
    send
}

pub(super) fn web(name: &str) -> bool {
    let name = name.trim();
    name.get(..7)
        .is_some_and(|s| s.eq_ignore_ascii_case("http://"))
        || name
            .get(..8)
            .is_some_and(|s| s.eq_ignore_ascii_case("https://"))
}

impl StoreInner {
    pub(super) fn reset_background(&mut self) {
        if let Some(queue) = &mut self.background {
            *queue = Queue::new(Arc::clone(&queue.wake));
            self.layout_snapshot.clear();
            self.cache.clear();
            self.order.clear();
            self.cache_bytes = 0;
        }
    }
}

impl ImageStore {
    /// A store whose first visible paint queues the decode. The host's wake
    /// callback only posts a signal and never receives a raw image pointer.
    pub fn background(wake: impl Fn() + Send + Sync + 'static) -> Self {
        let store = Self::new();
        store.inner.borrow_mut().background = Some(Queue::new(Arc::new(wake)));
        store
    }

    /// Only the background store can load HTTP(S) destinations. Purge all
    /// web pixels and invalidate outstanding jobs before returning on opt-out.
    pub(crate) fn set_remote_loading(&self, enabled: bool) {
        let mut inner = self.inner.borrow_mut();
        if inner.remote == enabled {
            return;
        }
        inner.remote = enabled;
        if let Some(queue) = &mut inner.background {
            let mut replacement = Queue::new(Arc::clone(&queue.wake));
            replacement.checked = std::mem::take(&mut queue.checked);
            *queue = replacement;
            inner
                .order
                .retain(|key| !matches!(key, CacheKey::Destination(name) if web(name)));
            inner
                .cache
                .retain(|key, _| !matches!(key, CacheKey::Destination(name) if web(name)));
            inner.cache_bytes = inner
                .cache
                .values()
                .flatten()
                .map(|image| image.byte_len())
                .sum();
        }
    }

    pub(super) fn lookup_cached(&self, name: &str) -> ImageLookup {
        let inner = self.inner.borrow();
        let key = CacheKey::Destination(name.to_owned());
        if let Some(Some(image)) = inner.cache.get(&key) {
            return ImageLookup::ready(image.path.clone(), Rc::clone(image));
        }
        ImageLookup::default()
    }

    /// Called by paint for visible widgets only. Filesystem and web requests
    /// for the same destination are coalesced until their reply is processed.
    pub(super) fn request(&self, name: &str) -> Option<(PathBuf, Rc<DecodedImage>)> {
        let mut inner = self.inner.borrow_mut();
        let remote = web(name);
        if remote && !inner.remote {
            return None;
        }
        let key = CacheKey::Destination(name.to_owned());
        let hit = inner.cache.get(&key);
        let cached = hit.is_some();
        let ready = hit
            .and_then(Option::as_ref)
            .map(|image| (image.path.clone(), Rc::clone(image)));
        if cached {
            inner.stats.hits += 1;
            touch(&mut inner, &key);
            if remote {
                return ready;
            }
        }
        let dpi = inner.dpi;
        let StoreInner {
            background,
            document_dir,
            ..
        } = &mut *inner;
        let Some(queue) = background else {
            return ready;
        };
        if queue.pending.contains(name) {
            return ready;
        }
        let previous = if let Some((key, at)) = queue.checked.get(name).filter(|_| cached) {
            if at.elapsed() < RECHECK {
                return ready;
            }
            Some(key.clone())
        } else {
            None
        };
        if queue.pending.len() >= PENDING {
            queue.deferred = true;
            return ready;
        }
        let local = if remote {
            None
        } else if let Ok(path) = resolve_image_path(document_dir.as_deref(), name) {
            Some(path)
        } else {
            return ready;
        };
        let job = Job {
            target: Target::attachment(dpi.max(192), remote),
            name: name.to_owned(),
            local,
            previous,
            active: Arc::downgrade(&queue.session),
            send: queue.send.clone(),
            wake: Arc::clone(&queue.wake),
        };
        let lane = if remote { &WEB } else { &FILES };
        if lane.with(|sender| sender.send(job).is_ok()) {
            queue.pending.insert(name.to_owned());
            if !cached {
                inner.stats.misses += 1;
            }
        }
        ready
    }

    /// Drain ready results in one UI turn. Even if the document changed
    /// while loading, reflow finds the current occurrences by destination.
    pub(crate) fn take_changes(&self) -> (HashSet<String>, bool) {
        let mut inner = self.inner.borrow_mut();
        let mut changed = HashSet::new();
        let mut retry = false;
        while let Some(queue) = &mut inner.background {
            let Ok(Reply {
                name,
                version,
                change,
            }) = queue.receive.try_recv()
            else {
                break;
            };
            queue.pending.remove(&name);
            retry |= std::mem::take(&mut queue.deferred);
            if !web(&name) {
                queue
                    .checked
                    .insert(name.clone(), (version, Instant::now()));
            }
            let Change::Loaded(pixels) = change else {
                continue;
            };
            let key = CacheKey::Destination(name.clone());
            if pixels.is_some() {
                inner.stats.decodes += 1;
            } else {
                inner.stats.failures += 1;
            }
            if pixels.is_some() || matches!(inner.cache.get(&key), Some(Some(_))) {
                changed.insert(name);
            }
            insert(&mut inner, key, pixels.map(Rc::new));
        }
        (changed, retry)
    }
}
